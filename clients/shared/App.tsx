import {
  appendDraft,
  appendMessage,
  draftsWithFiles,
  isCommandDraft,
  isShellDraft,
  isSlashDraft,
  literalDraft,
  messageDraft,
  messageText,
  offlineJournal,
  restoredOf,
  type OfflineJournal,
} from "./offline";
import { TerminalSnapshots } from "./terminalSnapshots";
import { Outbox } from "./Outbox";
import { ReadAloudControl } from "./ReadAloudControl";
import { UploadController, unfinished } from "./uploads";
import { QueuedText, SentMessage, attachmentWait } from "./ComposerAttachments";
import {
  splitAttachments,
  withAttachments,
  type NamedFile,
} from "./attachmentText";
import { UsageButton, UsagePanel } from "./UsageLimits";
import { Composer, Drafts, composerMemory, useHasDraft } from "./Composer";
import { ModelPicker, openModelPicker } from "./ModelPicker";
import { onSaveNow } from "./save-now";
import {
  changeProblem,
  droppedBySwitch,
  droppedWords,
  withoutDroppedText,
} from "./modelPick";
import { MessageBody } from "./MessageBody";
import { ThreadBox, aboutThread } from "./ThreadMessage";
import { ConversationSearch, NeedsYouInbox } from "./InboxSearch";
import { PaneResize } from "./LayoutOptions";
import { stepTextSize, textSizeShortcut } from "./layoutPreferences";
import {
  WORKSPACE_REFRESH_MS,
  labelOf,
  resolveWorkspace,
  workspaceEntries,
  workspaceId,
  workspaceLabel,
} from "./workspaceTree";
import { attentionSummary } from "./attentionSummary";
import { connectionWords, errorMessage } from "./errors";
import { savedAppearance } from "./appearance";
import { useHostAPI } from "./host";
import {
  Fragment,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  memo,
  useRef,
  useState,
  lazy,
  Suspense,
  type CSSProperties,
  type FormEvent,
  type ReactNode,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  Asterisk,
  Wrench,
  ArrowLeft,
  ArrowDown,
  ArrowUpRight,
  Plus,
  PanelLeftClose,
  PanelLeftOpen,
  PanelRightClose,
  PanelRightOpen,
  LayoutGrid,
  MessageSquare,
  Bell,
  Search,
  Settings2,
  TerminalSquare,
  X,
  ChevronDown,
  ChevronRight,
  MoreHorizontal,
  GitBranch,
  Square,
  Pin,
  Server,
  Activity,
  FileText,
  Trash2,
  Volume2,
  Check,
  CheckCircle2,
  Circle,
  ExternalLink,
  Download,
  Eye,
  Gauge,
  Filter,
  AlertCircle,
  Cpu,
  Pencil,
  CirclePause,
  Scissors,
  Shrink,
  WifiOff,
} from "lucide-react";
import {
  commands as applicationCommands,
  parameters,
  commandArguments,
  confirmationOf,
  type Command,
} from "./commands";
import { accessLevel, accessOutcome } from "./orchestrator-access";
import { engineNotice } from "./engineHubs";
import type {
  Attention,
  InboxSource,
  DesktopEvent,
  EngineHub,
  HubEvent,
  Json,
  OperationOptions,
  TerminalSession,
  Thread,
  ViewState,
} from "./types";
import {
  CopyButton,
  DataView,
  Dialog,
  Empty,
  FieldInput,
  LinkConfirm,
  Markdown,
  Spinner,
} from "./ui";
import { DeleteBriefView } from "./DeleteBrief";
import {
  findThread,
  pickerSources,
  resolveField,
  splitFields,
} from "./fieldChoices";
import { CommandResult } from "./CommandResult";
import { AssistanceNotice, useAssistance, type Summary } from "./assistance";
import { announcements, voiceHint } from "./voice";
import {
  blocksOf,
  mergeEvents,
  foldRoutineBlocks,
  messageTime,
} from "./transcript";
import { Manager, JobLog, navSection, type Section } from "./Managers";
import { ActionsMenu, type MenuItem } from "./ActionsMenu";
import { StatusStrip, type StripItem } from "./StatusStrip";
import {
  attentionKindLabel,
  hubOffline,
  isOffline,
  offlineNoticeText,
  offlineThreads,
} from "./connectivity";
import { PermissionModePicker, ThreadActions } from "./ThreadActions";
import "./palette.css";
import { useEditorSessions } from "./editors";
import { localWorkingDirectory } from "./paths";
import { approvalShortcut, canRespond } from "./attention";
import { mayAnswer } from "./arming";
import { useArming } from "./useArming";
import { scrollCue } from "./scrollCue";
import {
  LoopChip,
  LoopContext,
  LoopEditorDialog,
  LoopEndedLine,
  LoopSetupCard,
  LoopsSection,
  NewThreadLoopLine,
  ReviewLoopOffer,
  isPhone,
  type LoopActions,
} from "./LoopViews";
import {
  countedRounds,
  endedLately,
  auditingWords,
  endedLoops,
  boxWaits,
  endedWords,
  implementRequest,
  loopAccess,
  loopSlash,
  newThreadLoop,
  newThreadRequest,
  newThreadValues,
  sendAsLoop,
  startedNotice,
  startedWords,
  offerReviewSetting,
  offersReview,
  requestLine,
  reviewRequest,
  type EditorSource,
  type ImplementRequest,
  type LoopControlAction,
  type LoopState,
  type ReviewRequest,
} from "./loops";
import {
  announce,
  attentionAnnouncement,
  focusableWithin,
  handleRovingKey,
  prepareAnnouncer,
  scrollBehavior,
  turnAnnouncement,
  useModal,
} from "./a11y";
import { omarchyProperties } from "./omarchy";
import {
  type AwaitedTurn,
  AWAIT_LIMIT_MS,
  animateChange,
  animateSetting,
  conversationWorks,
  cursorPlace,
  lastTurnEnd,
  stillAwaited,
} from "./working";
import { omarchyInkVar, parseHex, threadInk, threadStyle } from "./threadColor";
const Terminal = lazy(() =>
  import("./Terminal").then((module) => ({ default: module.Terminal })),
);

const noAttention: Attention[] = [];
const initial: ViewState = {
  threads: [],
  attention: [],
  decisions: [],
  decisions_seen: 0,
  head: 0,
};
/** The Manage pages, then Settings. Other sections render one of these pages (Boxes and
 * Usage are parts of Machines & accounts and Activity; Read aloud and Hub & storage are
 * Settings pages): `navSection` says which entry is current for them. */
const nav: { id: Section; label: string; icon: typeof Activity }[] = [
  { id: "accounts", label: "Machines & accounts", icon: Server },
  { id: "jobs", label: "Activity", icon: Activity },
  { id: "memory", label: "Context & memory", icon: FileText },
  { id: "trash", label: "Trash", icon: Trash2 },
  { id: "settings", label: "Settings", icon: Settings2 },
];
/** The words the topbar shows for a section. */
function sectionTitle(section: Section): string {
  if (section === "grid") return "Threads";
  if (section === "attention") return "Needs you";
  if (section === "decisions") return "Decisions";
  return nav.find((n) => n.id === navSection(section))?.label || "";
}
const statusIcon = (status: string) =>
  status === "running" || status === "background" ? (
    <span className="working-dot" />
  ) : status === "waiting" ? (
    <AlertCircle size={12} />
  ) : status === "done" ? (
    <CheckCircle2 size={12} />
  ) : (
    <Circle size={10} />
  );

/** What `orchestrator.access` did, in words, as Settings › Orchestrator says it. */
function AccessResult({ value }: { value: Json }) {
  const outcome = accessOutcome(value);
  return (
    <>
      <p className="success-text">{outcome.text}</p>
      {outcome.warning && (
        <p className="error-text" role="alert">
          {outcome.warning}
        </p>
      )}
    </>
  );
}
function operationAction(command: Command, again: boolean) {
  const labels: Record<string, string> = {
    new: "Create thread",
    delete: "Delete thread",
    restore: "Restore",
    rename: "Rename",
    mode: "Change mode",
    model: "Change model",
    park: "Park thread",
    resume: "Resume thread",
    stop: "Stop thread",
  };
  const label = labels[command.id] || command.title.replace(/…$/, "");
  return again ? `${label} again` : label;
}
/** A list of strings saved in local storage; anything else there reads as empty. */
function storedList(key: string): string[] {
  try {
    const saved = JSON.parse(localStorage.getItem(key) || "[]");
    return Array.isArray(saved)
      ? saved.filter((v): v is string => typeof v === "string").slice(0, 256)
      : [];
  } catch {
    return [];
  }
}
/** Draw with the selected Omarchy theme (Linux, System appearance): every token comes from
 * `omarchyProperties`, which keeps the theme's colours where they read and adjusts the
 * others (shared/omarchy.ts). A theme without a usable background and text: the app's own. */
function applyOmarchyTheme(theme: Record<string, string> | null | undefined) {
  const root = document.documentElement;
  const properties = omarchyProperties(theme);
  root.dataset.omarchy = properties ? "true" : "false";
  if (!properties) return;
  for (const [name, value] of Object.entries(properties))
    root.style.setProperty(name, value);
}

export default function App({
  deviceScopes,
  onReady,
  headerAccessory,
  onDismissKeyboard,
  notices: hostNotices,
}: {
  deviceScopes?: string[];
  onReady?: () => void;
  headerAccessory?: ReactNode;
  onDismissKeyboard?: () => void;
  /** The host's own notices for the status strip (the desktop's update), ranked after the
   * connection's and before the assistance notices. */
  notices?: StripItem[];
} = {}) {
  const hostApi = useHostAPI();
  const [allowedMethods, setAllowedMethods] = useState<string[]>();
  const permitted = (scope: string) =>
    !deviceScopes || deviceScopes.includes(scope);
  const commands = useMemo(
    () =>
      applicationCommands.filter(
        (command) =>
          !deviceScopes ||
          (!command.method
            ? permitted("terminal")
            : !!allowedMethods?.includes(command.method)),
      ),
    [deviceScopes, allowedMethods],
  );
  // Machines & accounts is for a device with `admin`; Settings shows what a device may change.
  const visibleNav = nav.filter(
    (n) => n.id !== "accounts" || permitted("admin"),
  );

  const [view, setView] = useState(initial);
  const [workspace, setWorkspace] = useState("default");
  const [hostId, setHostId] = useState("local");
  const [inboxSources, setInboxSources] = useState<InboxSource[]>([]);
  const [inboxRefreshing, setInboxRefreshing] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [homePath, setHomePath] = useState("");
  const [workspaces, setWorkspaces] = useState<Json[]>([]);
  // The listing as last read, for `connect` to take a name for its workspace's id.
  const listingRef = useRef<Json[]>([]);
  listingRef.current = workspaces;
  const [paths, setPaths] = useState<Json>();
  // Other running workspaces' hubs whose engine is not the app's (desktop only).
  const [staleHubs, setStaleHubs] = useState<EngineHub[]>([]);
  const [info, setInfo] = useState<Json>();
  const [connected, setConnected] = useState(false);
  const [connecting, setConnecting] = useState(true);
  const [connectionError, setConnectionError] = useState("");
  const [error, setError] = useState("");
  const [section, setSection] = useState<Section>("chat");
  const [sidebar, setSidebar] = useState(() => window.innerWidth > 800);
  const [narrow, setNarrow] = useState(
    () => window.matchMedia("(max-width:800px)").matches,
  );
  const sidebarRef = useRef<HTMLElement>(null);
  // On narrow layouts the sidebar is an overlay sheet ("More"): treat it as modal.
  const sidebarModal = narrow && sidebar;
  useModal(sidebarRef, {
    active: sidebarModal,
    onClose: () => setSidebar(false),
    inertBackground: false,
    initialFocus: (root) =>
      focusableWithin(root).find((node) =>
        node.matches('[aria-current="page"]'),
      ),
  });
  const [hovering, setHovering] = useState(false);
  const [focus, setFocus] = useState(false);
  const [parked, setParked] = useState(false);
  const [collapsed, setCollapsed] = useState<string[]>(() =>
    storedList("twr.sidebar.collapsed"),
  );
  const pendingOpen = useRef<{
    workspace: string;
    thread?: string;
    talk: boolean;
    then?: () => void;
  }>(undefined);
  /** Opens Needs you at a thread's request, in its workspace (the tray, notifications). */
  const openAttention = useRef<(workspace?: string, thread?: string) => void>(
    () => {},
  );
  const [pins, setPins] = useState<string[]>(() => storedList("twr.pins"));
  const [selected, setSelected] = useState<string>();
  const [opened, setDestination] = useState<string>();
  const detailsToggle = useRef<HTMLButtonElement>(null);
  const observedDestination = useRef<string | undefined>(undefined);
  // The message drafts, by destination: outside React state, so that typing re-renders
  // the composer alone (Composer.tsx).
  const [drafts] = useState(() => new Drafts());
  const [composer] = useState(composerMemory);
  const draftSaveTimer = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  );
  // A message on its way into the outbox: the drafts wait to save until it is there and
  // its draft is cleared, so a save never writes back the text the outbox just took.
  const pendingEnqueue = useRef<{ key: string } | undefined>(undefined);
  const [journal, setJournal] = useState<OfflineJournal>();
  const [offlineNotice, setOfflineNotice] = useState("");
  useEffect(() => {
    const reset = (event: Event) => {
      if ((event as CustomEvent).detail?.hostId === hostId) {
        drafts.update(() => ({}));
        // The box's files go too, at once and for good: the next save would write their
        // names and paths again.
        uploads.clear();
        setJournal(offlineJournal(hostApi, hostId));
        setOfflineNotice("");
      }
    };
    const ready = (event: Event) => {
      if ((event as CustomEvent).detail?.hostId !== hostId) return;
      const saved = offlineJournal(hostApi, hostId);
      void saved
        .load()
        .then(() => {
          drafts.restoreSpoken(saved.snapshot.spokenDrafts);
          drafts.update((current) => ({
            ...saved.snapshot.drafts,
            ...current,
          }));
          restoreFiles(saved.snapshot.draftFiles);
          setJournal(saved);
          setOfflineNotice("");
        })
        .catch((error) => setOfflineNotice(errorMessage(error)));
    };
    window.addEventListener("twr:offline-ready", ready);
    window.addEventListener("twr:offline-reset", reset);
    return () => {
      window.removeEventListener("twr:offline-reset", reset);
      window.removeEventListener("twr:offline-ready", ready);
    };
  }, [hostId]);
  const liveView = useRef(false);
  const hasLiveSnapshot = useRef(false);
  // Attached files stay on their conversation (ComposerAttachments shows them in the
  // message box): a message names the uploaded ones as it is sent (`withAttachments`).
  // They are keyed as drafts are, by conversation (`orchestrator` or a thread's id), and
  // saved with them on this device: names and paths of the uploaded ones.
  const [uploads] = useState(() => new UploadController(hostApi));
  /** A draft key's workspace and conversation: `<workspace>:<conversation>`. */
  const draftPlace = (key: string) => {
    const at = key.lastIndexOf(":");
    return { space: key.slice(0, at), conversation: key.slice(at + 1) };
  };
  /** Puts files saved with the drafts back on their conversations, uploaded. */
  const restoreFiles = (saved: Record<string, NamedFile[]> = {}) => {
    for (const [key, files] of Object.entries(saved)) {
      const { space, conversation } = draftPlace(key);
      if (files.length) uploads.restore(files, conversation, space);
    }
  };
  /**
   * Puts a message's text back in a draft (`key`: `<workspace>:orchestrator` or
   * `<workspace>:<thread>`), as Take back and the outbox do: the files it names go back on
   * the conversation as attachments, the rest of its text into the draft. `sent`: the text
   * is a message as the hub has it (Take back, Put back), not a draft as typed: escaped
   * where it starts the draft (`appendMessage`), so it is still a message, never a command
   * or a shell line.
   */
  const restoreDraft = (key: string, text: string, sent = false) => {
    if (!text.trim()) return;
    const { body, files } = splitAttachments(text);
    const add = sent ? appendMessage : appendDraft;
    if (!files.length) {
      drafts.set(key, (old) => add(old, text));
      return;
    }
    const { space, conversation } = draftPlace(key);
    uploads.restore(files, conversation, space);
    if (body.trim()) drafts.set(key, (old) => add(old, body));
  };
  useEffect(() => () => uploads.dispose(), [uploads]);
  useEffect(() => uploads.setWorkspace(workspace), [uploads, workspace]);
  // Saves the drafts on this device 350 ms after the last change to any of them, into the
  // storage epoch of that change. A change to a conversation's uploaded files (one uploaded,
  // sent, removed or put back) saves at once, and as the app goes away (`save-now.ts`: the
  // desktop window closing, the phone app going to the background, the page unloading)
  // whatever still waits for its delay saves now.
  useEffect(() => {
    if (!journal) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = () => {
      clearTimeout(timer);
      if (draftSaveTimer.current === timer) draftSaveTimer.current = undefined;
      timer = undefined;
    };
    const save = (epoch: number) =>
      journal
        .drafts(drafts.all(), epoch, drafts.spoken(), uploads.committed())
        .then(() => setOfflineNotice(""))
        .catch((error) => setOfflineNotice(errorMessage(error)));
    const changed = (delay = 350) => {
      const epoch = journal.epoch;
      const persist = () => {
        if (pendingEnqueue.current) {
          timer = setTimeout(persist, 100);
          draftSaveTimer.current = timer;
          return;
        }
        if (draftSaveTimer.current === timer)
          draftSaveTimer.current = undefined;
        timer = undefined;
        void save(epoch);
      };
      stop();
      timer = setTimeout(persist, delay);
      draftSaveTimer.current = timer;
    };
    changed();
    const unsubscribe = drafts.subscribe(() => changed());
    // Upload progress changes nothing saved: only a file uploaded, sent or removed does.
    // At once means once what changed it is done (a message put back restores its files,
    // then its text): a save between the two would write the files without the text.
    let files = JSON.stringify(uploads.committed());
    const stopFiles = uploads.subscribe(() => {
      const now = JSON.stringify(uploads.committed());
      if (now === files) return;
      files = now;
      changed(0);
    });
    // `waitingOnly`: only a save still waiting (the page unloading, as on a reload): one with
    // nothing to save would write the whole record from memory over anything stored since
    // (the outbox included). The app going away (`save-now.ts`) saves either way: the desktop
    // holds its close for the answer, and an answer at once can find its quit still under way.
    const saveNow = async (waitingOnly = false) => {
      if (waitingOnly && timer === undefined && !pendingEnqueue.current) return;
      stop();
      // A message on its way into the outbox clears its draft first (up to 1.5 s, inside
      // the 2 s a closing desktop window waits); one still on its way keeps the drafts
      // saved before it, never writing back what it took.
      for (let i = 0; i < 15 && pendingEnqueue.current; i++)
        await new Promise((resolve) => setTimeout(resolve, 100));
      if (!pendingEnqueue.current) await save(journal.epoch);
    };
    const unregister = onSaveNow(() => saveNow());
    const unloading = () => void saveNow(true);
    window.addEventListener("pagehide", unloading);
    return () => {
      unsubscribe();
      stopFiles();
      unregister();
      window.removeEventListener("pagehide", unloading);
      stop();
    };
  }, [journal, drafts, uploads]);
  const [sending, setSending] = useState(false);
  // The thread a message in flight goes to, for its conversation's working cursor: from
  // the send until the hub says its turn runs (`awaited`, ./working).
  const [sendingTo, setSendingTo] = useState<string>();
  const [awaited, setAwaited] = useState<AwaitedTurn>();
  const slashPending = useRef(false);
  const [queued, setQueued] = useState<Json[]>([]);
  const [queueInfo, setQueueInfo] = useState<Json>({});
  const [shellCwd, setShellCwd] = useState<string>();
  const [shellJobs, setShellJobs] = useState<Json[]>([]);
  const [palette, setPalette] = useState(false);
  const [query, setQuery] = useState("");
  const [paletteIndex, setPaletteIndex] = useState(0);
  const [cliCommands, setCliCommands] = useState<Command[]>([]);
  const [slashCommands, setSlashCommands] = useState<
    { id: string; title: string }[]
  >([]);
  // `/usage` opens the usage limits above the message box (UsageLimits.tsx); the hub's
  // live view carries every account's usage, so a change there reads them again.
  const [usagePanel, setUsagePanel] = useState(false);
  // A workspace switch closes it: until the connection serves the new workspace, a read
  // could still answer for the one left.
  useEffect(() => setUsagePanel(false), [workspace]);
  useEffect(() => {
    if (connected)
      void hostApi
        .rpc("desktop.slash_commands")
        .then(setSlashCommands)
        .catch(() => {});
  }, [connected]);
  const [operation, setOperation] = useState<Command>();
  const [values, setValues] = useState<Record<string, any>>({});
  const [operationBusy, setOperationBusy] = useState(false);
  const [operationError, setOperationError] = useState("");
  const [result, setResult] = useState<Json>();
  const [refresh, setRefresh] = useState(0);
  const [transcriptRefresh, setTranscriptRefresh] = useState(0);
  const [queueRefresh, setQueueRefresh] = useState(0);
  const [terminals, setTerminals] = useState<TerminalSession[]>([]);
  const terminalSnapshots = useRef(new TerminalSnapshots());
  const [activeTerminal, setActiveTerminal] = useState<string>();
  const [terminalVisible, setTerminalVisible] = useState(true);
  const [confirmation, setConfirmation] = useState<{
    title: string;
    detail: string;
    /** The confirming button's label: the action it takes. */
    action: string;
    /** Something stops, goes or is interrupted: the button says so in danger style. */
    destructive?: boolean;
    run: () => void;
    /** A second way to go on, beside the confirming button (a switch without its summary). */
    alt?: { action: string; run: () => void };
  }>();
  const [workspaceModal, setWorkspaceModal] = useState(false);
  const [newWorkspace, setNewWorkspace] = useState("");
  const [showTools, setShowTools] = useState(false);
  const [showThinking, setShowThinking] = useState(false);
  const [events, setEvents] = useState<HubEvent[]>([]);
  const [transcriptLoading, setTranscriptLoading] = useState(false);
  const [transcriptError, setTranscriptError] = useState("");
  const [earliestTurn, setEarliestTurn] = useState<number>();
  const [earlierBusy, setEarlierBusy] = useState(false);
  const [earlierError, setEarlierError] = useState("");
  const recentTurn = useRef<number | undefined>(undefined);
  const earlierRequest = useRef<number | undefined>(undefined);
  const connectGeneration = useRef(0);
  // Whether `workspace` is an id the app holds (given as one, found in the listing, or what a
  // connect said it serves), not a name a person typed that nothing resolved yet: only then
  // does Reconnect ask for it by id alone.
  const workspaceHeld = useRef(false);
  const transcriptGeneration = useRef(0);
  const activeThread = useRef<string | undefined>(undefined);
  /** The conversation whose transcript on screen was loaded live from the hub. */
  const liveTranscript = useRef<string | undefined>(undefined);
  const activeSubscription = useRef("");
  const pendingEvents = useRef<HubEvent[]>([]);
  const eventTimer = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  );
  const transcriptRetry = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  );
  const connectionRef = useRef(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const fail = useCallback((e: unknown) => setError(errorMessage(e)), []);
  const rpc = useCallback(
    (method: string, params: Json = {}) => hostApi.rpc(method, params),
    [],
  );
  const usageRevision = useMemo(
    () => workspace + ":" + JSON.stringify(view.usage ?? null),
    [workspace, view.usage],
  );
  const composerCommands = useMemo(() => {
    const listed = slashCommands.length ? slashCommands : commands;
    return listed.some((command) => command.id === "usage")
      ? listed
      : [...listed, { id: "usage", title: "Usage limits: how much is left" }];
  }, [slashCommands, commands]);
  const orchestrator = view.threads.find((t) => t.is_orchestrator);
  // Where the composer sends: a worker thread, or none for the orchestrator. Opening the
  // orchestrator's own thread (`/open orchestrator`, its row, a workspace's opened before
  // its threads are known) opens its main conversation, so every path that reads
  // `destination` (the send, the model picker, the header, the drafts and files) treats it
  // as the orchestrator, never as a worker; and the choice is dropped, so a later switch
  // doesn't leave it on the retired thread.
  const destination =
    opened !== undefined && opened === orchestrator?.id ? undefined : opened;
  useEffect(() => {
    if (opened !== undefined && opened === orchestrator?.id)
      setDestination(undefined);
  }, [opened, orchestrator?.id]);
  // A switch of the orchestrator's model or effort gives it a new thread: its files stay
  // on its conversation, and those whose upload has not begun go to the new thread.
  useEffect(() => {
    if (orchestrator)
      uploads.retarget("orchestrator", workspace, orchestrator.id);
  }, [uploads, workspace, orchestrator?.id]);
  const target = destination
    ? view.threads.find((t) => t.id === destination)
    : orchestrator;
  const draftKey = workspace + ":" + (destination || "orchestrator");
  // Whether the box is empty, not what it says: App renders again when typing starts or
  // the box is cleared, never on each key.
  const hasDraft = useHasDraft(drafts, draftKey);
  const selectedThread = view.threads.find((t) => t.id === selected);
  // A phone shows the inspector over the conversation: a notice goes inside it, in the
  // flow, never over its controls.
  const noticeInInspector = !!selectedThread && isPhone();
  // The desktop tray/menu bar, Dock badge and notifications mirror what needs the user in
  // every workspace: this one's live view and the others' latest reads. The live view's
  // stream starts over on each (re)connection and resync, so what it lists first is not
  // taken for news (desktop/notify-state.ts).
  const [resyncs, setResyncs] = useState(0);
  const liveStream = useRef({ epoch: 0, connected: false, resyncs: 0 });
  // Rounds each running loop has run, by loop id: its end's notification counts them (the
  // view of an ended loop keeps none). The plan check's `p1` is no round of the ladder.
  const loopRounds = useRef(new Map<string, number>());
  for (const thread of view.threads) {
    const running = thread.loop as LoopState | undefined;
    if (running?.id) {
      loopRounds.current.set(running.id, countedRounds(running.rounds));
      if (loopRounds.current.size > 500)
        loopRounds.current.delete(loopRounds.current.keys().next().value!);
    }
  }
  useEffect(() => {
    if (!window.twrApp) return;
    const stream = liveStream.current;
    if ((connected && !stream.connected) || resyncs !== stream.resyncs)
      stream.epoch++;
    stream.connected = connected;
    stream.resyncs = resyncs;
    window.twrApp.setAttention(
      attentionSummary({
        current: workspace,
        currentName: labelOf(workspaces, workspace),
        hubId: hostId,
        live: connecting
          ? undefined
          : { threads: view.threads, attention: view.attention },
        liveStream: connected
          ? `live:${hostId}:${workspace}:${stream.epoch}`
          : undefined,
        sources: inboxSources,
        loopRounds: loopRounds.current,
      }),
    );
  }, [
    view.threads,
    view.attention,
    inboxSources,
    workspace,
    hostId,
    connected,
    connecting,
    resyncs,
  ]);
  const [visibleRoutines, setVisibleRoutines] = useState<string[]>([]);
  // The conversation's working cursor (./working): while a message to it is in flight or
  // awaited, and while its thread works, never while it waits on the user.
  const waitingForTurn = stillAwaited(awaited, target, events, Date.now());
  const working = conversationWorks({
    thread: target,
    attention: view.attention,
    sending: !!target && sendingTo === target.id,
    awaited: waitingForTurn,
  });
  useEffect(() => {
    if (!awaited) return;
    if (!waitingForTurn && awaited.thread === target?.id) {
      setAwaited(undefined);
      return;
    }
    // A turn that never shows running stops being awaited, even if nothing else changes.
    const timer = setTimeout(
      () => setAwaited((old) => (old === awaited ? undefined : old)),
      Math.max(0, awaited.at + AWAIT_LIMIT_MS - Date.now()),
    );
    return () => clearTimeout(timer);
  }, [awaited, waitingForTurn, target?.id]);
  const presentedEvents = useMemo(() => {
    const resolved = new Set(view.went_on || []);
    return events.map((event) =>
      event.stall && resolved.has(event.stall)
        ? { ...event, routine: true }
        : event,
    );
  }, [events, view.went_on]);
  const assistance = useAssistance({
    workspace,
    connected: connected && permitted("operate"),
    visible: section === "chat",
    target,
    events: presentedEvents,
    hasDraft,
    refresh,
    visibleRoutines,
    threads: view.threads,
  });
  // The suggestion taken into the box, until it is edited: a message sent as it was
  // suggested says so. Only `send` reads it, so it is not state.
  const acceptedSuggestion = useRef<{ key: string; text: string }>(undefined);
  function acceptSuggestion() {
    if (!assistance.suggestion) return;
    // Escaped as Take back does: a suggestion is a message, never a command.
    drafts.set(draftKey, literalDraft(assistance.suggestion));
    acceptedSuggestion.current = { key: draftKey, text: assistance.suggestion };
    input.current?.focus();
  }
  const forgetAcceptedSuggestion = useCallback(() => {
    acceptedSuggestion.current = undefined;
  }, []);
  async function setAssistance(key: "suggest" | "summaries", value: boolean) {
    try {
      await hostApi.configSet(["tui"], key, value);
      setRefresh((n) => n + 1);
    } catch (error) {
      fail(error);
    }
  }
  const openOperation = useCallback(
    (
      command: Command,
      initialValues: Json = {},
      { fixed = false }: OperationOptions = {},
    ) => {
      setPalette(false);
      setOperation(command);
      const threads = threadsRef.current;
      // Opened for a thread (the inspector, its ⋯ menu, a slash command naming one): the
      // form says which in its subtitle instead of asking. Anywhere else (the palette, a
      // slash command naming no thread) the thread given is only the picker's first choice.
      const given =
        !command.cli &&
        command.fields.some((f) => f.key === "thread") &&
        findThread(threads, initialValues.thread);
      setFixedThread(fixed && given ? given.name : undefined);
      // Change permission mode opens on the thread's current mode.
      if (command.id === "mode" && given && !initialValues.mode)
        initialValues = { ...initialValues, mode: given.mode };
      const opened = {
        _cwd: initialValues._cwd || localWorkingDirectory(target, homePath),
        ...Object.fromEntries(
          command.fields.map((f) => [
            f.key,
            (f.type === "words" && Array.isArray(initialValues[f.key])
              ? initialValues[f.key]
                  .map((word: string) => JSON.stringify(word))
                  .join(" ")
              : initialValues[f.key]) ??
              (command.id === "delete" && f.key === "threads"
                ? initialValues.thread
                : undefined) ??
              // Orchestrator access opens on the level the hub reports.
              (command.id === "access" && f.key === "access"
                ? accessLevel(infoRef.current?.orchestrator?.access)
                : undefined) ??
              f.initial ??
              (f.type === "boolean" ? false : ""),
          ]),
        ),
      };
      setValues(opened);
      setMoreOpen(splitFields(command.fields, opened).open);
      setOperationError("");
      setResult(undefined);
    },
    [target?.worktree, target?.repo, target?.box_name, homePath],
  );
  const infoRef = useRef(info);
  infoRef.current = info;
  const threadsRef = useRef(view.threads);
  threadsRef.current = view.threads;
  // The thread a form was opened for (its name), its More options disclosure, and the
  // lists its pickers read once it opens (`pickerSources`): null for one that failed.
  const [fixedThread, setFixedThread] = useState<string>();
  const [moreOpen, setMoreOpen] = useState(false);
  const [pickerLists, setPickerLists] = useState<Record<string, Json>>({});
  useEffect(() => {
    setPickerLists({});
    if (!operation) return;
    let live = true;
    for (const method of pickerSources(operation)) {
      const allowed =
        connected && (!deviceScopes || !!allowedMethods?.includes(method));
      const settle = (value: Json) => {
        if (live) setPickerLists((old) => ({ ...old, [method]: value }));
      };
      if (!allowed) settle(null);
      else
        void rpc(method)
          .then((value) => settle(value ?? null))
          .catch(() => settle(null));
    }
    return () => {
      live = false;
    };
  }, [operation, connected]);
  const action = useCallback(
    (id: string, initialValues: Json = {}, options?: OperationOptions) => {
      const command = commands.find((c) => c.id === id);
      // Choosing the first orchestrator starts from the one the hub would start: the
      // configured runtime with its configured model and effort (`[orchestrator] model /
      // effort`), unless the caller named a runtime of its own.
      const o = infoRef.current?.orchestrator;
      if (id === "orch" && !initialValues.runtime && o && !o.thread) {
        const runtime = o.configured?.runtime || o.runtime;
        if (runtime) {
          const model = o.configured ? o.configured.model : o.model;
          const effort = o.configured ? o.configured.effort : o.effort;
          initialValues = {
            ...(model ? { model } : {}),
            ...(effort ? { effort } : {}),
            ...initialValues,
            runtime,
          };
        }
      }
      if (command) openOperation(command, initialValues, options);
    },
    [openOperation, commands],
  );
  const actionRef = useRef(action);
  actionRef.current = action;
  const cliAction = useCallback(
    (path: string, initialValues: Json = {}) => {
      const command = cliCommands.find((c) => c.cli?.join(" ") === path);
      if (command) openOperation(command, initialValues);
      else
        void hostApi
          .catalog()
          .then((list) => {
            setCliCommands(list);
            const found = list.find((c) => c.cli?.join(" ") === path);
            if (found) openOperation(found, initialValues);
            else fail("This workflow is not available in the bundled CLI.");
          })
          .catch(fail);
    },
    [cliCommands, openOperation, fail],
  );
  const refreshInfo = useCallback(async () => {
    const value = await rpc("hub.info");
    setInfo(value);
  }, [rpc]);
  // What the model pickers offer (`orchestrator.show` `models`), once per hub: a list that
  // changes only with twr. An older hub has none, and its model fields stay free text.
  const [modelCatalog, setModelCatalog] = useState<Json>();
  useEffect(() => {
    setModelCatalog(undefined);
    if (!connected) return;
    let live = true;
    void rpc("orchestrator.show")
      .then((show) => {
        if (live) setModelCatalog(show?.models);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [connected, workspace, rpc]);
  // `[loops] offer_review` (`config.show`), once per connection: the Review loop button on
  // a finished turn with changes. An older hub has no `loops`, and offers it.
  const [offerReview, setOfferReview] = useState(true);
  // `[tui] animate` too: `false` keeps the conversation's working cursor a still `_`. Read
  // again when the conversation shows it changed (the orchestrator sets it at once).
  const [animate, setAnimate] = useState(true);
  // The latest change seen, kept while a worker's conversation (which has none) is open.
  const [animateChanged, setAnimateChanged] = useState<string>();
  const animateChangeShown = animateChange(events);
  useEffect(() => {
    if (animateChangeShown) setAnimateChanged(animateChangeShown);
  }, [animateChangeShown]);
  useEffect(() => {
    if (!connected) return;
    let live = true;
    void rpc("config.show")
      .then((config) => {
        if (!live) return;
        setOfferReview(offerReviewSetting(config));
        setAnimate(animateSetting(config));
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [connected, workspace, rpc, animateChanged]);
  const refreshWorkspaces = useCallback(async () => {
    const value = await hostApi.cli(["ws", "list", "--json"]);
    if (value.code !== 0) throw new Error(value.stderr || value.stdout);
    const parsed = JSON.parse(value.stdout);
    setWorkspaces(Array.isArray(parsed) ? parsed : parsed.workspaces || []);
  }, []);
  const inboxGeneration = useRef(0);
  // `quiet`: the sidebar's background reads, which neither show progress nor report errors.
  const refreshInboxSources = useCallback(
    async (quiet = false) => {
      if (!hostApi.inboxSources) return;
      const generation = ++inboxGeneration.current;
      if (!quiet) setInboxRefreshing(true);
      try {
        const sources = await hostApi.inboxSources();
        if (generation === inboxGeneration.current)
          setInboxSources(
            sources.map((source) => ({
              ...source,
              // This hub's workspaces by name, as its listing says them.
              ...(source.hubId === hostId && !source.workspaceName
                ? {
                    workspaceName: labelOf(
                      listingRef.current,
                      source.workspace,
                    ),
                  }
                : {}),
              updatedAt:
                source.updatedAt ||
                (!source.cached && !source.error && source.running !== false
                  ? Date.now()
                  : undefined),
            })),
          );
      } catch (error) {
        if (generation === inboxGeneration.current) {
          setInboxSources((old) =>
            old.map((source) => ({ ...source, cached: true })),
          );
          if (!quiet) fail(error);
        }
      } finally {
        if (generation === inboxGeneration.current) setInboxRefreshing(false);
      }
    },
    [hostApi, fail, hostId],
  );
  useEffect(() => {
    if (section === "attention" && connected) void refreshInboxSources();
  }, [section, connected, workspace, refreshInboxSources]);
  // The sidebar lists every workspace's threads, as the TUI's does: while it shows, the other
  // workspaces are re-read now and then, all of them from one `twr ws list --json --detail`.
  const sidebarReads = sidebar && connected && workspaces.length > 1;
  useEffect(() => {
    if (!sidebarReads) return;
    const read = () => {
      if (document.visibilityState !== "hidden") void refreshInboxSources(true);
    };
    read();
    const timer = setInterval(read, WORKSPACE_REFRESH_MS);
    document.addEventListener("visibilitychange", read);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", read);
    };
  }, [sidebarReads, workspace, refreshInboxSources]);
  // The desktop also reads them on its main process's beat (`inbox-poll`), whatever the
  // sidebar shows and while the window is hidden, so that its tray, badge and
  // notifications cover every workspace. A shown sidebar reads on its own timer.
  const inboxPoll = useRef(() => {});
  inboxPoll.current = () => {
    if (!connected || workspaces.length < 2) return;
    if (sidebarReads && document.visibilityState !== "hidden") return;
    void refreshInboxSources(true);
  };
  const openTerminal = useCallback(
    async (
      request: Parameters<typeof hostApi.terminalOpen>[0],
      throwOnFailure = false,
    ) => {
      try {
        terminalSnapshots.current.changed();
        const session = await hostApi.terminalOpen(request);
        terminalSnapshots.current.changed();
        setTerminals((old) => [...old, session]);
        setActiveTerminal(session.id);
        setTerminalVisible(true);
        return session;
      } catch (e) {
        if (throwOnFailure) throw e;
        fail(e);
      }
    },
    [fail],
  );
  const connect = useCallback(
    async (selector: string, options?: { byId?: boolean }) => {
      // By id (what the hub, the gateway and the saved state name it by). An id the app holds
      // (`byId`: a listing's, the bootstrap's, a push's, an inbox source's, the one shown) is
      // that workspace or none: once it is gone, never another renamed into it. A selector a
      // person typed (`/ws`, a new workspace's name) is by name, else by id.
      const byId = options?.byId === true;
      const listed = byId
        ? undefined
        : resolveWorkspace(listingRef.current, selector);
      const name = byId ? selector : (listed ?? selector);
      workspaceHeld.current = byId || listed !== undefined;
      const generation = ++connectGeneration.current;
      transcriptGeneration.current++;
      activeThread.current = undefined;
      connectionRef.current = false;
      setWorkspace(name);
      setSearchOpen(false);
      inboxGeneration.current++;
      setInboxRefreshing(false);
      setInboxSources((old) =>
        old.map((source) => ({ ...source, cached: true })),
      );
      liveView.current = false;
      hasLiveSnapshot.current = false;
      setView(initial);
      setConnected(false);
      setConnecting(true);
      setConnectionError("");
      setDestination(undefined);
      setSelected(undefined);
      setEvents([]);
      setInfo(undefined);
      setQueued([]);
      setPaths(undefined);
      setStaleHubs([]);
      setShellCwd(undefined);
      setShellJobs([]);
      setSection("chat");
      if (window.innerWidth <= 800) setSidebar(false);
      try {
        const value = await hostApi.connect(name, { byId });
        if (generation !== connectGeneration.current) return;
        // The id its hub serves, as it says it (a listing not read yet took no name).
        if (typeof value?.workspace === "string" && value.workspace) {
          setWorkspace(value.workspace);
          workspaceHeld.current = true;
        }
        setPaths(value);
        // In the background: one `hub.info` per running workspace, at most a few seconds.
        void hostApi
          .engineHubs?.()
          .then((hubs) => {
            if (generation === connectGeneration.current) setStaleHubs(hubs);
          })
          .catch(() => {});
        await refreshInfo();
        await refreshWorkspaces();
        setRefresh((n) => n + 1);
      } catch (e) {
        if (generation === connectGeneration.current) {
          setConnectionError(e instanceof Error ? e.message : String(e));
          // The workspaces are listed all the same, so another one can be picked or made
          // (this one may have been removed).
          void refreshWorkspaces().catch(() => {});
        }
      } finally {
        if (generation === connectGeneration.current) setConnecting(false);
      }
    },
    [refreshInfo, refreshWorkspaces],
  );
  useEffect(() => {
    const open = (event: Event) => {
      const next = (event as CustomEvent<{ workspace?: string }>).detail
        ?.workspace;
      const show = () => {
        setSection("attention");
        setSidebar(false);
      };
      if (next && next !== workspace)
        void connect(next, { byId: true }).then(show);
      else show();
    };
    window.addEventListener("twr:open-attention", open);
    return () => window.removeEventListener("twr:open-attention", open);
  }, [connect, workspace]);
  useEffect(() => {
    let refreshingTerminals = false;
    let terminalsDirty = false;
    let stopped = false;
    const api = hostApi;
    const refreshTerminals = () => {
      if (stopped) return;
      if (refreshingTerminals) {
        terminalsDirty = true;
        return;
      }
      refreshingTerminals = true;
      const revision = terminalSnapshots.current.begin();
      void api
        .bootstrap()
        .then((boot) => {
          const sessions = terminalSnapshots.current.apply(
            revision,
            boot.terminals || [],
          );
          if (stopped) return;
          if (!sessions) {
            terminalsDirty = true;
            return;
          }
          setTerminals(sessions);
          setActiveTerminal((id) =>
            sessions.some((session) => session.id === id)
              ? id
              : sessions.at(-1)?.id,
          );
        })
        .catch(() => {})
        .finally(() => {
          refreshingTerminals = false;
          if (terminalsDirty && !stopped) {
            terminalsDirty = false;
            refreshTerminals();
          }
        });
    };
    const unsubscribe = hostApi.onEvent((event) => {
      if (event.type === "resync" && event.scope !== "control")
        refreshTerminals();
      if (event.type === "resync" && event.scope !== "terminal") {
        setTranscriptRefresh((n) => n + 1);
        setResyncs((n) => n + 1);
      }
      if (event.type === "inbox-poll") inboxPoll.current();
      if (event.type === "state" && event.state) {
        liveView.current = true;
        hasLiveSnapshot.current = true;
        setView(event.state);
        if (connectionRef.current) setConnected(true);
      }
      if (event.type === "connection") {
        const restored = event.connected && !connectionRef.current;
        connectionRef.current = !!event.connected;
        if (!event.connected) liveView.current = false;
        setConnected(!!event.connected && liveView.current);
        setConnectionError(event.error || "");
        if (restored) {
          refreshTerminals();
          setRefresh((n) => n + 1);
          setTranscriptRefresh((n) => n + 1);
        }
      }
      if (event.type === "theme") applyOmarchyTheme(event.theme);
      if (event.type === "error")
        fail(event.error || "An unexpected desktop error occurred");
      if (
        event.type === "thread" &&
        event.subscription === activeSubscription.current &&
        event.event &&
        event.event.thread === activeThread.current
      ) {
        pendingEvents.current.push(event.event);
        if (!eventTimer.current) {
          const subscription = event.subscription;
          eventTimer.current = setTimeout(() => {
            eventTimer.current = undefined;
            const batch = pendingEvents.current.splice(0);
            if (subscription === activeSubscription.current)
              setEvents((old) => mergeEvents(old, batch));
          }, 40);
        }
      }
      if (
        event.type === "thread" &&
        event.ended === "replaced" &&
        event.subscription === activeSubscription.current &&
        event.thread === activeThread.current
      ) {
        activeSubscription.current = "";
        setTranscriptRefresh((n) => n + 1);
      }
      if (
        event.type === "transcript-error" &&
        event.subscription === activeSubscription.current &&
        event.thread === activeThread.current
      ) {
        setTranscriptError(event.error || "Transcript disconnected");
        if (!transcriptRetry.current)
          transcriptRetry.current = setTimeout(() => {
            transcriptRetry.current = undefined;
            setTranscriptRefresh((n) => n + 1);
          }, 2000);
      }
      if (event.type === "config-error") {
        setConnectionError(event.error || "Configuration needs repair");
        setSection("settings");
      }
      if (event.type === "terminal-exit") {
        terminalSnapshots.current.changed();
        setTerminals((old) =>
          old.map((t) => (t.id === event.id ? { ...t, exited: true } : t)),
        );
      }
      if (event.type === "terminal-removed") {
        if (event.id) terminalSnapshots.current.removed(event.id);
        setTerminals((old) => old.filter((t) => t.id !== event.id));
      }
      if (event.type === "menu-new") actionRef.current("new");
      if (event.type === "menu-settings") {
        setSection("settings");
        setSidebar(false);
      }
      if (event.type === "menu-attention")
        openAttention.current(event.workspace, event.thread);
      if (event.type === "menu-text-larger") stepTextSize("larger", "menu");
      if (event.type === "menu-text-smaller") stepTextSize("smaller", "menu");
      if (event.type === "menu-text-reset") stepTextSize("reset", "menu");
      if (event.type === "menu-palette") {
        setPalette(true);
        setQuery("");
      }
    });
    const initialTerminalRevision = terminalSnapshots.current.begin();
    void hostApi
      .bootstrap()
      .then((boot) => {
        if (stopped) return;
        const id = boot.hostId || "local";
        setHostId(id);
        const saved = offlineJournal(hostApi, id);
        void saved
          .load()
          .then(async () => {
            // Migrate previous mobile message drafts into device-encrypted storage.
            const oldKey = `twr.mobile.drafts.${document.documentElement.dataset.hub || ""}`;
            let legacy: Record<string, string> = {};
            try {
              legacy = JSON.parse(localStorage.getItem(oldKey) || "{}");
            } catch {}
            // Their files' pairs, as an older app wrote them into a draft, move onto
            // the conversations' files (the journal does the same for its own drafts).
            const previous = draftsWithFiles(
              Object.fromEntries(
                Object.entries(legacy || {}).filter(
                  (entry): entry is [string, string] =>
                    typeof entry[1] === "string",
                ),
              ),
            );
            const restored = { ...previous.drafts, ...saved.snapshot.drafts };
            restoreFiles(previous.draftFiles);
            restoreFiles(saved.snapshot.draftFiles);
            if (Object.keys(previous.drafts).length) {
              await saved.drafts(
                restored,
                undefined,
                undefined,
                uploads.committed(),
              );
              localStorage.removeItem(oldKey);
            }
            drafts.restoreSpoken(saved.snapshot.spokenDrafts);
            drafts.update((current) => ({ ...restored, ...current }));
            setJournal(saved);
            setOfflineNotice(saved.historyError);
          })
          .catch((error) => setOfflineNotice(errorMessage(error)));
        setAllowedMethods(boot.allowed_methods);
        document.documentElement.dataset.platform = boot.platform;
        const sessions = terminalSnapshots.current.apply(
          initialTerminalRevision,
          boot.terminals || [],
        );
        if (sessions) {
          setTerminals(sessions);
          setActiveTerminal(sessions.at(-1)?.id);
        } else refreshTerminals();
        document.documentElement.dataset.theme = savedAppearance();
        applyOmarchyTheme(boot.theme);
        setHomePath(boot.home);
        return connect(boot.workspace, { byId: !boot.typed }).then(() =>
          onReady?.(),
        );
      })
      .catch(fail);
    void hostApi.catalog().then(setCliCommands).catch(fail);
    return () => {
      stopped = true;
      unsubscribe();
      if (eventTimer.current) clearTimeout(eventTimer.current);
      eventTimer.current = undefined;
      pendingEvents.current = [];
    };
  }, []);
  useEffect(() => {
    if (!journal || connected || hasLiveSnapshot.current) return;
    const cached = journal.snapshot.workspaces[workspace];
    if (cached) {
      setView(cached.view);
      setEvents(
        cached.transcripts[
          target?.id ||
            cached.view.threads.find((t) => t.is_orchestrator)?.id ||
            ""
        ] || [],
      );
    }
  }, [journal, connected, workspace, target?.id]);
  const latestCache = useRef({
    view,
    events,
    thread: activeThread.current,
    transcriptLoading,
    transcriptError,
  });
  latestCache.current = {
    view,
    events,
    thread: activeThread.current,
    transcriptLoading,
    transcriptError,
  };
  useEffect(() => {
    if (!journal || !hasLiveSnapshot.current) return;
    let saved: typeof latestCache.current | undefined;
    const save = () => {
      const latest = latestCache.current;
      if (
        saved?.view === latest.view &&
        saved.events === latest.events &&
        saved.thread === latest.thread
      )
        return;
      void journal
        .cache(
          workspace,
          latest.view,
          !latest.transcriptLoading && !latest.transcriptError
            ? latest.thread
            : undefined,
          latest.events,
        )
        .then(() => {
          saved = latest;
        })
        .catch((error) => setOfflineNotice(errorMessage(error)));
    };
    // Flush on loss and throttle streaming history instead of postponing it forever.
    save();
    if (!connected) return;
    const timer = setInterval(save, 5000);
    return () => clearInterval(timer);
  }, [journal, workspace, connected]);
  // Whether the sidebar shows in the wide layout, kept while the window is narrow (where the
  // sidebar is the More sheet and starts closed) so that widening the window brings back what
  // the wide layout had. A tiling window manager (Hyprland on Omarchy) narrows and widens the
  // window each time another one opens or closes beside it.
  const wideSidebar = useRef(true);
  useEffect(() => {
    if (!narrow) wideSidebar.current = sidebar;
  }, [narrow, sidebar]);
  useEffect(() => {
    const media = window.matchMedia("(max-width:800px)");
    const change = () => {
      setNarrow(media.matches);
      setSidebar(media.matches ? false : wideSidebar.current);
    };
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, []);
  useEffect(() => {
    if (!connected) return;
    const timer = setInterval(() => {
      void refreshInfo().catch(() => {});
      void refreshWorkspaces().catch(() => {});
    }, 10000);
    return () => clearInterval(timer);
  }, [connected, refreshInfo, refreshWorkspaces]);
  useEffect(() => {
    const id = target?.id;
    const previousThread = activeThread.current;
    activeThread.current = id;
    const generation = ++transcriptGeneration.current;
    const buffered = pendingEvents.current.splice(0);
    const shownEvents = latestCache.current.events;
    // Only a change of conversation clears the transcript.
    const kept =
      connected &&
      id &&
      previousThread === id &&
      liveTranscript.current === id &&
      shownEvents.length
        ? mergeEvents(shownEvents, buffered)
        : undefined;
    // A disconnect keeps the live transcript on screen; its reconnect catches up.
    if (previousThread !== id || !hasLiveSnapshot.current)
      liveTranscript.current = undefined;
    setEvents((previous) =>
      kept
        ? mergeEvents(previous, buffered)
        : !connected && hasLiveSnapshot.current && previousThread === id
          ? mergeEvents(previous, buffered)
          : !connected && journal && id
            ? journal.snapshot.workspaces[workspace]?.transcripts[id] || []
            : [],
    );
    setTranscriptError("");
    setEarlierError("");
    setEarlierBusy(false);
    if (!kept) {
      setEarliestTurn(undefined);
      recentTurn.current = undefined;
    }
    activeSubscription.current = "";
    if (eventTimer.current) clearTimeout(eventTimer.current);
    eventTimer.current = undefined;
    pendingEvents.current = [];
    if (!id || !connected) {
      setTranscriptLoading(false);
      return;
    }
    setTranscriptLoading(true);
    void (async () => {
      // The same conversation again (a reconnect, a resync, a retry after a transcript
      // error): keep what is on screen and catch up from its last event, so the view,
      // its older turns and its scroll position stay. Far behind, reload it instead.
      if (kept?.length) {
        const last = kept[kept.length - 1].seq;
        let page = await rpc("thread.transcript", {
          thread: id,
          since_seq: last,
          limit: 500,
        });
        if (generation !== transcriptGeneration.current) return;
        const fresh: HubEvent[] = [...page.events];
        for (let pages = 1; page.more && pages < 8; pages++) {
          page = await rpc("thread.transcript", {
            thread: id,
            since_seq: page.next,
            limit: 500,
          });
          if (generation !== transcriptGeneration.current) return;
          fresh.push(...page.events);
        }
        if (generation !== transcriptGeneration.current) return;
        if (!page.more) {
          setEvents((old) => mergeEvents(old, fresh));
          liveTranscript.current = id;
          const subscription = String(generation);
          activeSubscription.current = subscription;
          await rpc("desktop.subscribe", {
            thread: id,
            since: page.next || last,
            subscription,
          });
          return;
        }
        setEarliestTurn(undefined);
      }
      let page: Json;
      try {
        page = await rpc("thread.transcript", { thread: id, limit: 500 });
      } catch (error) {
        // A newly created worker has no turn yet. Subscribe from zero rather than
        // leaving its first message without a live transcript connection.
        if (!/turn not found/i.test(String(error))) throw error;
        page = await rpc("thread.transcript", {
          thread: id,
          since_seq: 0,
          limit: 500,
        });
      }
      if (generation !== transcriptGeneration.current) return;
      const all: HubEvent[] = [...page.events];
      const firstTurn = page.turn as number | undefined;
      while (page.more) {
        page = await rpc("thread.transcript", {
          thread: id,
          turn: page.turn,
          since_seq: page.next,
          limit: 500,
        });
        if (generation !== transcriptGeneration.current) return;
        all.push(...page.events);
      }
      const cursor = page.next || 0;
      if (generation !== transcriptGeneration.current) return;
      // Show and subscribe to the recent turn before looking for older context
      // or the latest user message. Older-page failures must not block live use.
      recentTurn.current = firstTurn;
      setEarliestTurn(firstTurn);
      setEvents(all);
      liveTranscript.current = id;
      const subscription = String(generation);
      activeSubscription.current = subscription;
      await rpc("desktop.subscribe", {
        thread: id,
        since: cursor,
        subscription,
      });
    })()
      .catch((e) => {
        if (generation === transcriptGeneration.current)
          setTranscriptError(errorMessage(e));
      })
      .finally(() => {
        if (generation === transcriptGeneration.current)
          setTranscriptLoading(false);
      });
    return () => {
      // Fence both initial loading and older-page requests on switches/unmount.
      transcriptGeneration.current++;
    };
  }, [target?.id, connected, transcriptRefresh, rpc]);
  useEffect(() => {
    if (!target || !connected) {
      setQueued([]);
      return;
    }
    let live = true;
    const load = () =>
      void rpc("thread.queue", { thread: target.id })
        .then((value) => {
          if (live) {
            setQueued(
              Array.isArray(value)
                ? value
                : value.items || value.messages || value.queue || [],
            );
            setQueueInfo(value);
          }
        })
        .catch(() => {});
    load();
    const timer = setInterval(load, 2500);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [target?.id, connected, queueRefresh, rpc]);
  useEffect(() => {
    if (destination && view.threads.some((t) => t.id === destination)) {
      observedDestination.current = destination;
      return;
    }
    if (
      destination &&
      observedDestination.current === destination &&
      !view.threads.some((t) => t.id === destination) &&
      connected &&
      !connecting
    )
      setDestination(undefined);
  }, [destination, view.threads, connected, connecting]);
  useEffect(() => {
    const keyboard = (event: KeyboardEvent) => {
      if (event.defaultPrevented || document.querySelector("[role=dialog]"))
        return;
      const mac = ["darwin", "ios"].includes(
        document.documentElement.dataset.platform || "",
      );
      const menu = document.querySelector<HTMLDetailsElement>(
        ".actions-menu[open]",
      );
      if (event.key === "Escape" && menu) {
        event.preventDefault();
        menu.removeAttribute("open");
        menu.querySelector<HTMLElement>("summary")?.focus();
        return;
      }
      const mod = mac ? event.metaKey : event.ctrlKey;
      if (
        mod &&
        event.key.toLowerCase() === "f" &&
        !event.shiftKey &&
        !(event.target as HTMLElement)?.closest(".terminal-surface")
      ) {
        event.preventDefault();
        if (connectionRef.current && liveView.current) setSearchOpen(true);
        return;
      }
      const inTerminal = (event.target as HTMLElement)?.closest(
        ".terminal-surface",
      );
      if (inTerminal) return;
      const textStep = textSizeShortcut(event, mac);
      if (textStep) {
        event.preventDefault();
        stepTextSize(textStep, "keyboard");
        return;
      }
      if (mod && event.key.toLowerCase() === "n") {
        event.preventDefault();
        actionRef.current("new");
        return;
      }
      if (mod && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setQuery("");
        setPalette(true);
        return;
      }
      if (mod && event.key.toLowerCase() === "b") {
        event.preventDefault();
        setSidebar((v) => !v);
      }
      if (mod && event.key.toLowerCase() === "g") {
        event.preventDefault();
        setSection((v) => (v === "grid" ? "chat" : "grid"));
      }
      if (
        mod &&
        (!mac || event.shiftKey) &&
        event.key.toLowerCase() === "f" &&
        !(event.target instanceof HTMLInputElement) &&
        !(event.target instanceof HTMLTextAreaElement)
      ) {
        event.preventDefault();
        setFocus((v) => !v);
      }
      if (mod && event.key === "," && permitted("admin")) {
        event.preventDefault();
        setSection("settings");
      }
      if (event.key === "Escape") {
        // The `/usage` panel above the message box closes first, a draft in the box or not
        // (a menu of the box's own that took the Esc has prevented it): Esc from the box
        // would otherwise leave the conversation with the panel still open.
        if (usagePanel && !event.defaultPrevented) {
          setUsagePanel(false);
          input.current?.focus();
          return;
        }
        if (event.target instanceof HTMLTextAreaElement && event.target.value)
          return;
        if (event.target instanceof HTMLInputElement) return;
        if (selected) setSelected(undefined);
        else if (destination) setDestination(undefined);
        input.current?.focus();
      }
    };
    const closeMenu = (event: PointerEvent) => {
      if (
        event.target instanceof Element &&
        event.target.closest(".actions-menu")
      )
        return;
      document.querySelector(".actions-menu[open]")?.removeAttribute("open");
    };
    window.addEventListener("keydown", keyboard);
    window.addEventListener("pointerdown", closeMenu);
    return () => {
      window.removeEventListener("keydown", keyboard);
      window.removeEventListener("pointerdown", closeMenu);
    };
  }, [selected, destination, usagePanel]);
  useEffect(() => {
    if (connected)
      void rpc("desktop.preferences", {
        pins,
        held: !!selected || hovering,
      }).catch(() => {});
  }, [pins, selected, hovering, connected, rpc]);
  useEffect(() => prepareAnnouncer(), []);
  // Screen-reader announcements. The transcript itself is not a live region, so
  // streaming output never floods the reader; only state changes are spoken.
  const connectionAnnounced = useRef("");
  useEffect(() => {
    if (connecting) return;
    const key = workspace + ":" + connected;
    const previous = connectionAnnounced.current;
    if (key === previous) return;
    connectionAnnounced.current = key;
    if (connected)
      announce(`Connected to ${labelOf(listingRef.current, workspace)}`);
    else if (previous)
      announce(
        `Disconnected from ${labelOf(listingRef.current, workspace)}${connectionError ? ". " + connectionWords(connectionError).text : ""}`,
      );
    else if (connectionError)
      announce(
        `Could not connect to ${labelOf(listingRef.current, workspace)}. ${connectionWords(connectionError).text}`,
      );
  }, [connected, connecting, workspace]);
  const knownAttention = useRef<{ workspace: string; ids: Set<string> }>(
    undefined,
  );
  useEffect(() => {
    if (!connected) return;
    const ids = new Set(view.attention.map((item) => item.attn_id));
    const known = knownAttention.current;
    knownAttention.current = { workspace, ids };
    if (!known || known.workspace !== workspace) return;
    const fresh = view.attention.filter((item) => !known.ids.has(item.attn_id));
    for (const item of fresh.slice(0, 3))
      announce(
        attentionAnnouncement({
          reason: item.reason,
          loop_setup: item.loop_setup === true,
          loop_stuck: item.loop_stuck === true,
          offline: isOffline(item),
          summary: item.summary,
          threadName: view.threads.find((t) => t.id === item.thread)?.name,
        }),
      );
    if (fresh.length > 3)
      announce(`${fresh.length - 3} more requests need you`);
  }, [view.attention, connected, workspace]);
  // A loop that ends is said, as a new request is: in any thread, not only the one shown.
  const knownLoops = useRef<{ workspace: string; ids: Map<string, string> }>(
    undefined,
  );
  useEffect(() => {
    if (!connected) return;
    const known = knownLoops.current;
    const { said, known: ids } = endedLoops(
      known?.workspace === workspace ? known.ids : undefined,
      view.threads,
    );
    knownLoops.current = { workspace, ids };
    for (const words of said.slice(0, 3)) announce(words);
  }, [view.threads, connected, workspace]);
  // A loop that starts or stops waiting on its thread's remote box is said once, in any
  // thread: the loop line and the inspector show it, in words.
  const knownBoxWaits = useRef<{
    workspace: string;
    ids: Map<string, string>;
  }>(undefined);
  useEffect(() => {
    if (!connected) return;
    const known = knownBoxWaits.current;
    const { said, known: ids } = boxWaits(
      known?.workspace === workspace ? known.ids : undefined,
      view.threads,
    );
    knownBoxWaits.current = { workspace, ids };
    for (const words of said.slice(0, 3)) announce(words);
  }, [view.threads, connected, workspace]);
  const turnBaseline = useRef<{ thread?: string; end?: string }>({});
  useEffect(() => {
    const end = events.findLast((event) => event.kind === "turn.ended");
    const id = end ? end.id || String(end.seq) : undefined;
    const baseline = turnBaseline.current;
    turnBaseline.current = { thread: target?.id, end: id };
    if (
      transcriptLoading ||
      !end ||
      baseline.thread !== target?.id ||
      baseline.end === id
    )
      return;
    announce(
      turnAnnouncement(
        destination ? target?.name || "Thread" : "Orchestrator",
        end.data?.result,
      ),
    );
  }, [events, transcriptLoading, target?.id]);
  useEffect(() => {
    if (result !== undefined && operation) announce(`${operation.title}: done`);
  }, [result]);
  const execute = async () => {
    if (!operation) return;
    const run = async () => {
      setOperationBusy(true);
      setOperationError("");
      try {
        if (operation.cli) {
          if (!values._cwd)
            throw new Error("Choose a working directory for this command.");
          const opened = await openTerminal(
            {
              args: commandArguments(operation, values),
              cwd: values._cwd || undefined,
              title: operation.title,
            },
            true,
          );
          if (!opened)
            throw new Error(
              "Could not open the terminal. Your form has been kept.",
            );
          setOperation(undefined);
        } else {
          let params = parameters(operation, values);
          // The New thread form's first prompt: the loop's task with Run as an
          // implementation loop on (`thread.new {loop}`), else sent once the thread exists.
          let firstPrompt: string | undefined;
          if (operation.method === "thread.new") {
            if (!values._cwd)
              throw new Error(
                "Choose a working directory to resolve project paths.",
              );
            ({ params, firstPrompt } = newThreadRequest(params));
            if (params.loop) liveAnswerCheck();
            params.desktop_cwd = values._cwd;
          }
          const value = await rpc(operation.method!, params);
          // A switch or reset: what it dropped is said, and the user's own offered back
          // (`afterSwitch`), never shown as raw text with its files' lines.
          const switched = ["orchestrator.use", "orchestrator.reset"].includes(
            operation.method!,
          );
          setResult(switched ? withoutDroppedText(value) : value);
          if (switched) afterSwitch(value);
          setRefresh((n) => n + 1);
          if (operation.method === "orchestrator.access")
            void refreshInfo().catch(() => {});
          if (operation.id === "new") {
            setOperation(undefined);
            setDestination(value.id);
            setSelected(undefined);
            setSection("chat");
            const name = value.name || value.id;
            const loop = newThreadLoop(value);
            if (loop?.status === "error")
              fail(
                `${name} was made, but its implementation loop did not start: ${loop.message}`,
              );
            else if (loop?.status === "started")
              setNotice(startedNotice(name, "implement"));
            else if (loop?.status === "needs_setup")
              setNotice(
                `Choose ${name}'s loop settings on its setup card: it holds the task until you answer.`,
              );
            if (firstPrompt)
              await rpc("thread.send", {
                thread: value.id,
                prompt: firstPrompt,
              }).catch((error) => {
                // Kept in its box, to send again.
                drafts.set(workspace + ":" + value.id, (old) =>
                  appendMessage(old, firstPrompt!),
                );
                fail(
                  `${name} was made, but its first prompt was not sent: ${errorMessage(error)}`,
                );
              });
          } else if (operation.id === "delete") {
            setOperation(undefined);
            setSection("attention");
          }
        }
      } catch (e) {
        const message = errorMessage(e);
        setOperationError(message);
        // A field the error is about, or New thread's missing folder, is shown.
        if (
          splitFields(operation.fields, {}, message).open ||
          (operation.method === "thread.new" && !values._cwd)
        )
          setMoreOpen(true);
      } finally {
        setOperationBusy(false);
      }
    };
    const confirm = confirmationOf(operation, values);
    // Full access asks only when it changes something.
    const unchanged =
      operation.id === "access" &&
      values.access === accessLevel(infoRef.current?.orchestrator?.access);
    if (confirm && !unchanged)
      setConfirmation({
        title: confirm.title,
        detail: confirm.detail,
        action: confirm.action || operationAction(operation, false),
        destructive: true,
        run: () => void run(),
      });
    else await run();
  };
  const reviewDictation = (key: string, text: string) => {
    setConfirmation({
      title: "Confirm spoken message",
      detail: `Heard “${text}”. Spoken text never answers a request, changes a mode, or runs a composer command by itself. Review it in the message box before sending it as typed.`,
      action: "Review in message box",
      run: () => {
        drafts.review(key, text);
        input.current?.focus();
      },
    });
  };
  const send = async (event?: FormEvent) => {
    event?.preventDefault();
    const draft = drafts.get(draftKey);
    // The conversation's uploaded files go with the message, named after its text
    // (`withAttachments`); a composer command and a shell line take none. A message waits
    // while a file is still on its way (Send is disabled, and says why).
    // Files another message on its way reserved are not this one's.
    const attached =
      target && !isCommandDraft(draft)
        ? uploads.available(destination || "orchestrator", workspace)
        : [];
    if (attached.some(unfinished)) {
      announce(attachmentWait(attached));
      return;
    }
    const files = attached.flatMap((item) =>
      item.path ? [{ id: item.id, name: item.file.name, path: item.path }] : [],
    );
    if (!permitted("operate") || (!draft.trim() && !files.length) || sending)
      return;
    const spoken = drafts.isSpoken(draftKey);
    if (spoken && !connected) return;
    if (spoken && (draft.startsWith("/") || draft.startsWith("!"))) {
      reviewDictation(draftKey, draft);
      return;
    }
    if (!connected && (!journal || isCommandDraft(draft))) return;
    if (isSlashDraft(draft)) {
      await submitSlash(draft);
      return;
    }
    if (!target) {
      fail(
        "Choose an orchestrator or open a worker thread before sending a message.",
      );
      return;
    }
    // Reserved before anything is awaited: a hands-free message sent meanwhile can't name
    // them too. Released in the end unless this message took them.
    const fileIds = files.map((file) => file.id);
    if (!uploads.reserve(fileIds)) return;
    setSending(true);
    // A message (not a `!` command) to a hub that is there starts a turn: its
    // conversation shows the working cursor from now on.
    const turnTo = connected && !isShellDraft(draft) ? target.id : undefined;
    const endedBefore = lastTurnEnd(events);
    setSendingTo(turnTo);
    const key = draftKey;
    const text = messageText(draft);
    // What is sent, and what the outbox keeps to put back in the draft: with the files.
    const outgoing = withAttachments(text, files);
    const kept = withAttachments(draft, files);
    // Once the message holds them (sent, or saved in the outbox), they leave the box.
    let taken = false;
    const takeFiles = () => {
      if (taken) return;
      taken = true;
      uploads.take(fileIds);
    };
    try {
      let response: Json;
      if (isShellDraft(draft)) {
        const share = text.startsWith("!!");
        const command = text.slice(share ? 2 : 1).trim();
        if (!command)
          throw new Error(
            "Enter a shell command after !, or use !! to share its result.",
          );
        if (/^cd(?:\s|$)/.test(command)) {
          if (destination)
            throw new Error(
              "This thread runs in its worktree. Use its embedded terminal to change directories.",
            );
          response = await rpc("shell.cd", {
            cwd: shellCwd,
            dir: command.slice(2).trim() || "~",
          });
          setShellCwd(response.cwd);
        } else {
          response = await rpc("shell.run", {
            command,
            share,
            ...(destination
              ? { thread: destination }
              : shellCwd
                ? { cwd: shellCwd }
                : {}),
          });
          setShellJobs((old) =>
            [...old, { job: response.job, command }].slice(-5),
          );
        }
      } else {
        const method = destination ? "thread.send" : "say";
        const params = destination
          ? { thread: destination, prompt: outgoing }
          : {
              message: outgoing,
              seen_gseq: view.head,
              to: "orchestrator",
              ...(spoken
                ? { voice: true }
                : {
                    suggested:
                      acceptedSuggestion.current?.key === key &&
                      acceptedSuggestion.current.text === text,
                  }),
            };
        // Live replies to a waiting request use only the current visible head.
        // They never enter the delayed message outbox or receive automatic retries.
        const liveReply =
          !destination &&
          connected &&
          liveView.current &&
          view.attention.some(
            (item) =>
              item.reason === "permission" || item.reason === "question",
          );
        if (journal && hostApi.sendMessage && !liveReply && !spoken) {
          const pending = { key };
          pendingEnqueue.current = pending;
          const epoch = journal.epoch;
          clearTimeout(draftSaveTimer.current);
          draftSaveTimer.current = undefined;
          const message = await journal
            .enqueue(workspace, method, params, files.length ? kept : draft)
            .catch((error) => {
              if (pendingEnqueue.current === pending)
                pendingEnqueue.current = undefined;
              // The save this send stopped, done now: with the box's files, which may
              // hold one uploaded since the last save.
              void journal
                .drafts(
                  drafts.all(),
                  epoch,
                  drafts.spoken(),
                  uploads.committed(),
                )
                .catch(() => {});
              throw error;
            });
          takeFiles();
          drafts.set(key, (old) => (old === draft ? "" : old));
          // The outbox holds the message and the box is cleared: the drafts save again,
          // even when that cleared nothing (a message of files alone).
          if (pendingEnqueue.current === pending)
            pendingEnqueue.current = undefined;
          if (connected) response = await journal.deliver(message);
          else response = { saved_offline: true };
        } else response = await rpc(method, params);
      }

      if (spoken && response.action === "confirm") {
        reviewDictation(key, draft);
        return;
      }
      // What the outbox put back goes in the box once (`claim`): another delivery waiting
      // on the same message may have put it there already.
      for (const restored of journal?.claim(response.restored_drafts || []) ||
        [])
        restoreDraft(restored.key, restored.text);
      if (response.action === "pending") {
        // Files the outbox took go back on the conversation; others never left it. Once:
        // from the outbox, only if no other delivery put it back first.
        const back = response.restored_draft
          ? journal?.claim([response.restored_draft]).length
          : 1;
        if (back && taken) restoreDraft(key, kept);
        else if (back) drafts.set(key, (old) => appendDraft(old, draft));
        setSection("attention");
        throw new Error(
          "Message not sent. Review the waiting requests and answer the exact item shown.",
        );
      }
      drafts.set(key, (old) => (old === draft ? "" : old));
      takeFiles();
      if (turnTo && !response.saved_offline)
        setAwaited({ thread: turnTo, endedBefore, at: Date.now() });
      announce(
        response.saved_offline
          ? "Message saved on this device. It sends when the hub reconnects."
          : isShellDraft(draft)
            ? "Shell command started"
            : "Message sent",
      );
      setQueueRefresh((n) => n + 1);
    } catch (e) {
      // Earlier saved messages the hub held went back to their drafts before this failed.
      for (const restored of journal?.claim(restoredOf(e)) || [])
        restoreDraft(restored.key, restored.text);
      fail(e);
    } finally {
      uploads.release(fileIds);
      setSending(false);
      setSendingTo(undefined);
      input.current?.focus();
    }
  };
  /** Send as implementation loop: the draft is the task of a loop on the thread whose
   * conversation is shown. Live only, never to the outbox; an empty draft asks first, since
   * the task is then what the conversation already settled. */
  const sendAsImplementation = (started: () => void) => {
    const thread = destination
      ? view.threads.find((t) => t.id === destination)
      : undefined;
    if (!thread || thread.is_orchestrator || sending) return;
    const key = draftKey;
    const draft = drafts.get(key);
    if (drafts.isSpoken(key)) {
      reviewDictation(key, draft);
      return;
    }
    // The thread's uploaded files are part of the task, named after its text.
    const attached = uploads.available(thread.id, workspace);
    if (attached.some(unfinished)) {
      announce(attachmentWait(attached));
      return;
    }
    const files = attached.flatMap((item) =>
      item.path ? [{ id: item.id, name: item.file.name, path: item.path }] : [],
    );
    let plan: ReturnType<typeof sendAsLoop>;
    try {
      plan = sendAsLoop(
        isCommandDraft(draft) ? draft : withAttachments(draft, files),
      );
    } catch (error) {
      fail(error);
      return;
    }
    const fileIds = files.map((file) => file.id);
    const run = async () => {
      // Taken by another message since (the task names them): ask again.
      if (!uploads.reserve(fileIds)) {
        announce("Your files went with another message. Check the task again.");
        return;
      }
      setSending(true);
      try {
        if (
          await startImplement(thread.id, plan.task ? { task: plan.task } : {})
        ) {
          drafts.set(key, (old) => (old === draft ? "" : old));
          uploads.take(fileIds);
          started();
        }
      } finally {
        uploads.release(fileIds);
        setSending(false);
        input.current?.focus();
      }
    };
    if (plan.confirm)
      setConfirmation({
        title: `Start an implementation loop on ${thread.name} with no task?`,
        detail: `Nothing was typed, so the loop's task is what your conversation with ${thread.name} already settled. Its plan says how the thread reads it.`,
        action: "Start loop",
        run: () => void run(),
      });
    else void run();
  };
  // Voice mode (shared/voice.ts): a transcript goes to the orchestrator as it was heard,
  // marked spoken, so the hub never takes it for an answer or a mode change. Sent at once,
  // not through the offline outbox: it is said now, about what is on screen now.
  // The orchestrator conversation's uploaded files go with it, as with a typed message;
  // one still uploading waits for a later message (speech is not held back for it).
  const submitVoice = async (text: string): Promise<Json> => {
    if (!orchestrator)
      throw new Error("Choose an orchestrator before talking to it.");
    // Reserved at once, as a typed message does: a file goes with one message only.
    const files = uploads.ready("orchestrator", workspace);
    const fileIds = files.map((item) => item.id);
    if (!uploads.reserve(fileIds))
      throw new Error("Your files are going with another message.");
    try {
      const response = await rpc("say", {
        message: withAttachments(
          text,
          files.map((item) => ({ name: item.file.name, path: item.path! })),
        ),
        seen_gseq: view.head,
        to: "orchestrator",
        voice: true,
      });
      if (response.action === "pending") {
        setSection("attention");
        throw new Error(
          "Not sent: review the waiting requests and answer the exact item shown.",
        );
      }
      if (response.action !== "confirm") uploads.take(fileIds);
      setQueueRefresh((n) => n + 1);
      return response;
    } finally {
      uploads.release(fileIds);
    }
  };
  const voiceHintWords = useMemo(() => voiceHint(view.threads), [view.threads]);
  // What this device may have read aloud lately, for voice mode's echo check: the
  // orchestrator's last messages (kept while a worker's conversation is on screen) and the
  // sentences a speaker announces.
  // Read only when voice checks an utterance: not folded again on every event batch.
  const orchestratorEvents = useRef<HubEvent[]>([]);
  if (!destination && orchestrator) orchestratorEvents.current = events;
  const spokenLately = () => [
    ...blocksOf(orchestratorEvents.current)
      .filter((b) => b.kind === "assistant")
      .slice(-3)
      .map((b) => b.text),
    ...announcements(view.threads),
  ];
  async function submitSlash(text: string) {
    if (drafts.isSpoken(draftKey)) {
      reviewDictation(draftKey, drafts.get(draftKey));
      return;
    }
    if (slashPending.current) return;
    slashPending.current = true;
    setSending(true);
    try {
      const rawName = text.slice(1).trim().split(/\s/)[0];
      if (rawName === "usage") {
        setSection("chat");
        setUsagePanel(true);
        drafts.set(draftKey, "");
        return;
      }
      const extraRoutes: Record<string, Section> = {
        boxes: "boxes",
        jobs: "jobs",
        memory: "memory",
        maintenance: "maintenance",
      };
      if (extraRoutes[rawName]) {
        setSection(extraRoutes[rawName]);
        drafts.set(draftKey, "");
        return;
      }
      const parsed = await rpc("desktop.parse_slash", { line: text });
      const args = parsed.args;
      const chosen = destination || selected;
      const named = (name: string | undefined) =>
        view.threads.find(
          (thread) =>
            name !== undefined &&
            [thread.id, thread.name, ...(thread.aliases || [])].includes(name),
        );
      const thread = (name?: string) => name || chosen;
      const toggle = (
        value: boolean | null,
        update: (fn: (old: boolean) => boolean) => void,
      ) => update((old) => value ?? !old);
      switch (parsed.kind) {
        case "Back":
          setDestination(undefined);
          setSection("chat");
          break;
        case "Unsend": {
          const message = queued.findLast((message) => message.mine);
          const last = events.findLast(
            (event) =>
              event.kind === "turn.started" &&
              event.data.from === "user" &&
              event.data.ext?.twr?.ref != null,
          );
          const ref = message?.ref ?? last?.data.ext?.twr?.ref;
          if (ref == null)
            throw new Error(
              "No message can be taken back in this conversation.",
            );
          drafts.set(draftKey, "");
          await takeBack({ ref });
          return;
        }
        case "Open": {
          const target = named(args || chosen);
          if (!target)
            throw new Error("Select a thread or name it after /open.");
          setDestination(target.id);
          setSelected(undefined);
          setSection("chat");
          break;
        }
        case "Ws": {
          if (!args) setWorkspaceModal(true);
          else if (resolveWorkspace(workspaces, args) !== undefined)
            await connect(args);
          else {
            setNewWorkspace(args);
            setWorkspaceModal(true);
          }
          break;
        }
        case "WsNew": {
          if (!args) setWorkspaceModal(true);
          else {
            const made = await hostApi.cli(["ws", "new", args]);
            if (made.code) throw new Error(made.stderr || made.stdout);
            await refreshWorkspaces();
            await connect(args);
          }
          break;
        }
        case "AccountAdd":
          cliAction("account add", { runtime: args.runtime, name: args.name });
          break;
        case "Account": {
          let name = args.account,
            target = args.thread;
          // A thread named in the command is the form's; the conversation's is a default.
          let fixed = !!target;
          if (destination && target && !name && !named(target)) {
            name = target;
            target = destination;
            fixed = false;
          }
          if (!name)
            openOperation(
              {
                id: "account-show",
                title: "Current thread account",
                description:
                  "Read the thread’s current account without changing it.",
                group: "Accounts",
                method: "thread.get",
                fields: [{ key: "thread", label: "Thread", required: true }],
              },
              { thread: thread(target) },
              { fixed },
            );
          else
            action(
              "model",
              {
                thread: thread(target),
                account: name,
                outside_pin: args.outside_pin,
              },
              { fixed },
            );
          break;
        }
        case "Model": {
          const values = { ...args, thread: thread(args.thread) };
          const fixed = { fixed: !!args.thread };
          if (!args.model && !args.effort && !args.runtime)
            openOperation(
              {
                id: "model-show",
                title: "Current model, runtime and account",
                description:
                  "Read the thread’s current settings without changing them.",
                group: "Threads",
                method: "thread.get",
                fields: [{ key: "thread", label: "Thread", required: true }],
              },
              values,
              fixed,
            );
          else action("model", values, fixed);
          break;
        }
        case "Mode":
          action(
            "mode",
            { ...args, thread: thread(args.thread) },
            { fixed: !!args.thread },
          );
          break;
        case "Rename":
          action(
            "rename",
            { ...args, thread: thread(args.thread) },
            { fixed: !!args.thread },
          );
          break;
        case "New":
          // `/new <project> --implement <task>`: the form, with its switch on and the task
          // as its first prompt.
          action("new", newThreadValues(args));
          break;
        case "Delete":
          action("delete", { threads: args });
          break;
        case "Orch":
          action("orch", args);
          break;
        case "OrchPick":
          action("orch");
          break;
        case "Access":
          // `/access [limited|full]`: the palette's form, on the level named (Full still
          // asks first); with none, on the current level.
          action("access", args ? { access: args } : {});
          break;
        case "Clear":
          action("clear");
          break;
        case "Park":
        case "Resume":
        case "Trim":
        case "Stop":
        case "CompactContext":
          action(
            (
              {
                Park: "park",
                Resume: "resume",
                Trim: "trim",
                Stop: "stop",
                CompactContext: "compact",
              } as Record<string, string>
            )[parsed.kind],
            { thread: thread(args) },
            { fixed: !!args },
          );
          break;
        case "Attach": {
          const target = thread(args);
          if (!target) throw new Error("Choose a thread to attach.");
          await openTerminal({
            args: ["attach", target],
            title: "Attach " + target,
          });
          break;
        }
        case "Pin": {
          const target = named(thread(args));
          if (!target) throw new Error("Choose a thread to pin.");
          togglePin(target.id);
          break;
        }
        case "Parked":
          toggle(args, setParked);
          break;
        case "Focus":
          toggle(args, setFocus);
          break;
        case "Sidebar":
        case "Spaces":
          toggle(args, setSidebar);
          break;
        case "Compact":
          setSidebar((old) => (args === null ? !old : !args));
          break;
        case "Pane":
          setSection(
            args === "Needs"
              ? "attention"
              : args === "Threads"
                ? "grid"
                : "chat",
          );
          break;
        case "Grid":
          setSection((old) => (old === "grid" ? "chat" : "grid"));
          break;
        case "Decisions":
          setSection((old) => (old === "decisions" ? "chat" : "decisions"));
          break;
        case "Runner":
          setSection("boxes");
          break;
        case "Phone":
          // The TUI's /phone; the apps pair phones elsewhere (docs/mobile.md).
          throw new Error(
            "To pair a phone, use Let other devices connect in the hub switcher's Computers dialog on the desktop, or run twr phone on the hub's computer.",
          );
        case "Accounts":
          setSection("accounts");
          break;
        case "Settings":
          setSection("settings");
          break;
        case "Suggest":
        case "Summaries": {
          const key = parsed.kind === "Suggest" ? "suggest" : "summaries";
          await setAssistance(key, args ?? !assistance.settings?.[key]);
          break;
        }
        case "Trash": {
          if (args.kind === "List") setSection("trash");
          else if (args.kind === "Restore")
            action("restore", { item: args.args.item, as: args.args.as_name });
          else action("purge", { ...args.args, dry_run: true });
          break;
        }
        case "Read": {
          const cmd = args.cmd,
            speaker = args.on || undefined;
          if (cmd.kind === "Status") setSection("speech");
          else if (cmd.kind === "Last")
            action(
              "read",
              {
                last: cmd.args.n,
                thread: cmd.args.orch ? orchestrator?.id : destination,
                speaker,
              },
              { fixed: !!cmd.args.orch },
            );
          else if (cmd.kind === "This") {
            const event = events.findLast(
              (event) =>
                event.kind === "agent.text" &&
                event.data.final &&
                event.data.text,
            );
            if (!target || !event)
              throw new Error(
                "There is no completed message in this conversation to read.",
              );
            // The message read is this thread's: the form is for it.
            action(
              "read",
              { thread: target.id, seq: event.seq, last: "", speaker },
              { fixed: true },
            );
          } else
            action("speech-control", {
              op: (
                {
                  On: "live",
                  Off: "live",
                  Stop: "stop",
                  Pause: "pause",
                  Resume: "resume",
                  Skip: "skip",
                  Voice: "voice",
                  Rate: "rate",
                } as Record<string, string>
              )[cmd.kind],
              speaker,
              live: cmd.kind === "On",
              voice: cmd.kind === "Voice" ? cmd.args : "",
              rate: cmd.kind === "Rate" ? cmd.args : "",
            });
          break;
        }
        case "Review": {
          const { thread: reviewed, ...request } = reviewRequest(args, chosen);
          if (await startReview(reviewed, request)) drafts.set(draftKey, "");
          return;
        }
        case "Implement": {
          // In a thread's conversation every word is the task; elsewhere a first word that
          // names a thread is the thread (twr-core `slash::implement_target`).
          const { thread: implemented, ...request } = implementRequest(args, {
            dive: destination,
            chosen: selected || destination,
            threads: view.threads,
          });
          const target = named(implemented);
          if (!target) throw new Error(`No thread named ${implemented}.`);
          if (target.is_orchestrator)
            throw new Error(
              "The orchestrator runs no loop: name a worker thread.",
            );
          if (await startImplement(target.id, request))
            drafts.set(draftKey, "");
          return;
        }
        case "Loop": {
          const what = loopSlash(args, chosen);
          if (what.kind === "saved") setLoopEditor(what);
          else {
            const target = named(what.thread);
            if (!target) throw new Error(`No thread named ${what.thread}.`);
            if (what.kind === "status") showLoop(target.id);
            else {
              if (await controlLoop(target.id, what.action))
                drafts.set(draftKey, "");
              return;
            }
          }
          break;
        }
        case "Quit":
          await hostApi.quit();
          break;
        case "Help":
          setQuery("");
          setPalette(true);
          break;
        case "Mouse":
          throw new Error(
            "Desktop text selection uses the operating system. Terminal mouse capture is controlled inside each terminal.",
          );
        default:
          throw new Error("No desktop action for this command.");
      }
      drafts.set(draftKey, "");
    } catch (error) {
      fail(error);
    } finally {
      slashPending.current = false;
      setSending(false);
    }
  }
  async function exportConversation() {
    if (!target) return;
    try {
      let page = await rpc("thread.transcript", {
        thread: target.id,
        since_seq: 0,
        limit: 500,
      });
      const all: HubEvent[] = [...page.events];
      while (page.more) {
        page = await rpc("thread.transcript", {
          thread: target.id,
          since_seq: page.next,
          limit: 500,
        });
        all.push(...page.events);
      }
      await hostApi.exportText(
        `${target.name}-conversation.md`,
        blocksOf(all)
          .map((b) => `## ${b.kind} · ${b.ts}\n\n${b.text}\n${b.detail || ""}`)
          .join("\n\n"),
      );
    } catch (error) {
      fail(error);
    }
  }
  // A queued message's Take back / Send now run once at a time: its buttons are disabled
  // while its request is in flight.
  const [queueBusy, setQueueBusy] = useState<unknown[]>([]);
  const queueInFlight = useRef(new Set<unknown>());
  async function queueAction(message: Json, run: () => Promise<void>) {
    const ref = message.ref;
    if (queueInFlight.current.has(ref)) return;
    queueInFlight.current.add(ref);
    setQueueBusy([...queueInFlight.current]);
    try {
      await run();
    } finally {
      queueInFlight.current.delete(ref);
      setQueueBusy([...queueInFlight.current]);
    }
  }
  const takeBack = (message: Json) =>
    queueAction(message, () => withdrawMessage(message));
  const sendNow = (message: Json) =>
    queueAction(message, () => sendMessageNow(message));
  async function withdrawMessage(message: Json) {
    try {
      const response = await rpc("message.withdraw", {
        thread: target?.id,
        ref: message.ref,
      });
      if (!response.withdrawn)
        throw new Error(
          response.message || "This message can no longer be taken back.",
        );
      // Its files go back on the conversation, its text into the draft: still a message.
      restoreDraft(draftKey, String(response.prompt ?? ""), true);
      setQueueRefresh((n) => n + 1);
      input.current?.focus();
    } catch (error) {
      fail(error);
    }
  }
  async function sendMessageNow(message: Json) {
    try {
      const response = await rpc("message.send_now", {
        thread: target?.id,
        ref: message.ref,
      });
      if (!response.sent_now)
        throw new Error(
          response.message ||
            response.why ||
            response.reason ||
            "The message is still queued.",
        );
      setQueueRefresh((n) => n + 1);
    } catch (error) {
      fail(error);
    }
  }
  const togglePin = (id: string) =>
    setPins((old) => {
      const next = old.includes(id)
        ? old.filter((p) => p !== id)
        : [...old, id];
      try {
        localStorage.setItem("twr.pins", JSON.stringify(next));
      } catch {}
      return next;
    });
  const workers = view.threads.filter((t) => !t.is_orchestrator);
  const visible = workers.filter(
    (t) =>
      (parked || t.status !== "parked") &&
      (!focus ||
        ["running", "background", "waiting", "error"].includes(t.status) ||
        view.attention.some((a) => a.thread === t.id)),
  );
  const attentionByThread = useMemo(() => {
    const byThread = new Map<string, Attention[]>();
    for (const item of view.attention)
      byThread.set(item.thread, [...(byThread.get(item.thread) || []), item]);
    return byThread;
  }, [view.attention]);
  const attentionFor = (id: string) => attentionByThread.get(id) || noAttention;
  const openThread = useCallback((id: string) => {
    setDestination(id);
    setSection("chat");
    setSelected(undefined);
    if (window.innerWidth <= 800) setSidebar(false);
  }, []);
  const selectThread = useCallback(
    (id: string) => {
      if (document.documentElement.dataset.mobile === "true") setSelected(id);
      else openThread(id);
    },
    [openThread],
  );
  // Keep the workspace's rows available while its connection is being established.
  const entries = workspaceEntries(
    workspaces,
    workspace,
    hostId,
    inboxSources,
    connecting
      ? undefined
      : { threads: view.threads, attention: view.attention },
  );
  const toggleCollapsed = (name: string) =>
    setCollapsed((old) => {
      const next = old.includes(name)
        ? old.filter((n) => n !== name)
        : [...old, name];
      try {
        localStorage.setItem("twr.sidebar.collapsed", JSON.stringify(next));
      } catch {}
      return next;
    });
  /**
   * Opens a workspace's orchestrator (no `thread`) or one of its threads from the sidebar,
   * switching to the workspace first when it is another one. `talk` makes the thread the
   * message destination; otherwise it is selected, opening its inspector.
   * Clicks while the switch connects update the pending request instead of switching again.
   * `then` runs once it is open (a new thread's form, the grid).
   */
  const openIn = (
    name: string,
    thread?: string,
    talk = false,
    then?: () => void,
  ) => {
    const show = (
      id: string | undefined,
      toThread: boolean,
      after?: () => void,
    ) => {
      setSection("chat");
      if (!id) {
        setDestination(undefined);
        setSelected(undefined);
      } else if (toThread) {
        setDestination(id);
        setSelected(undefined);
        if (window.innerWidth <= 800) setSidebar(false);
      } else setSelected(id);
      after?.();
    };
    // `connect` names the new workspace at once: until it finishes, clicks there update
    // what opens once it has.
    const pending = pendingOpen.current;
    if (pending?.workspace === name) {
      pendingOpen.current = {
        workspace: name,
        thread,
        talk: pending.thread === thread ? pending.talk || talk : talk,
        then,
      };
      return;
    }
    if (name === workspace) return show(thread, talk, then);
    pendingOpen.current = { workspace: name, thread, talk, then };
    const switched = connect(name, { byId: true });
    // A later switch (here, the workspaces dialog, `/ws`) supersedes this one.
    const generation = connectGeneration.current;
    void switched.then(() => {
      const wanted = pendingOpen.current;
      if (wanted?.workspace !== name) return;
      pendingOpen.current = undefined;
      if (generation === connectGeneration.current)
        show(wanted.thread, wanted.talk, wanted.then);
    });
  };
  // Another workspace's request switches to it first, as the sidebar does.
  openAttention.current = (name, thread) => {
    const show = () => {
      setSection("attention");
      setSidebar(false);
      if (thread) setSelected(thread);
    };
    if (name && name !== workspace) openIn(name, thread, false, show);
    else show();
  };
  // Every attention answer (conversation cards, Needs you, the inspector, mobile) goes
  // through here: only a live hub view, never a cached one, can authorize it.
  const liveAnswerCheck = useCallback(() => {
    if (!connectionRef.current || !liveView.current)
      throw new Error(
        "Not connected to the live hub. Reconnect and review the current request.",
      );
    if (deviceScopes && !deviceScopes.includes("operate"))
      throw new Error("This device has read-only access.");
  }, [deviceScopes]);
  const respond = useCallback(
    async (item: Attention, answer: string, message?: string) => {
      liveAnswerCheck();
      await rpc("attention.respond", {
        attn_id: item.attn_id,
        revision: item.revision,
        answer,
        ...(message ? { message } : {}),
      });
    },
    [liveAnswerCheck, rpc],
  );
  const dismissAttention = useCallback(
    async (item: Attention) => {
      liveAnswerCheck();
      await rpc("attention.dismiss", {
        attn_id: item.attn_id,
        revision: item.revision,
      });
    },
    [liveAnswerCheck, rpc],
  );
  // Loops (shared/LoopViews.tsx): every start, control and settings save goes through these,
  // under the same live-view guard as answers: nothing goes to the outbox.
  const [loopEditor, setLoopEditor] = useState<EditorSource>();
  const [loopSettingsVersion, setLoopSettingsVersion] = useState(0);
  /** The thread whose inspector should bring its Loops section into view. */
  const [loopFocus, setLoopFocus] = useState<string>();
  const [notice, setNotice] = useState("");
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(""), 6000);
    return () => clearTimeout(timer);
  }, [notice]);
  // A success notice is about where it was given: going elsewhere clears it. (A notice
  // given with the move that goes with it, such as a new thread opening, stays: both
  // effects run after the same render, this place recorded first.)
  const place = `${section}\u0000${destination ?? ""}\u0000${selected ?? ""}`;
  const noticePlace = useRef(place);
  useEffect(() => {
    if (notice) noticePlace.current = place;
    // Recorded when the notice is given, not when the place changes.
  }, [notice]);
  useEffect(() => {
    if (noticePlace.current !== place) setNotice("");
  }, [place]);
  // Where a toast goes: under the header, the status strip and the conversation's heading,
  // so that it never covers their controls (`--toast-top`).
  useLayoutEffect(() => {
    if (!error && !notice) return;
    const main = document.getElementById("twr-main");
    if (!main?.getBoundingClientRect) return;
    const parts = () =>
      [
        ...main.querySelectorAll<HTMLElement>(
          ":scope > .topbar, :scope > .status-strip, .conversation-heading",
        ),
      ].filter((part) => part.getBoundingClientRect);
    const placeToast = () => {
      let bottom = 0;
      for (const part of parts())
        bottom = Math.max(bottom, part.getBoundingClientRect().bottom);
      if (bottom > 0)
        document.documentElement.style.setProperty(
          "--toast-top",
          `${Math.round(bottom)}px`,
        );
    };
    placeToast();
    window.addEventListener("resize", placeToast);
    const observer =
      typeof ResizeObserver === "undefined"
        ? undefined
        : new ResizeObserver(placeToast);
    // The work area too: a strip that comes or grows later shrinks it (the heading only
    // moves, which no observer of its own size sees).
    for (const part of [
      ...parts(),
      ...main.querySelectorAll<HTMLElement>(":scope > .work-area"),
    ])
      observer?.observe(part);
    return () => {
      window.removeEventListener("resize", placeToast);
      observer?.disconnect();
    };
  }, [error, notice, section, destination]);
  // An orchestrator switch that dropped queued messages says so, and offers to put the
  // user's own back in the orchestrator's message box, files and all (as Take back does).
  // One whose new orchestrator can't start (its program is missing, its start failed)
  // says that too.
  const afterSwitch = (result: Json) => {
    const problem = changeProblem(result);
    const { count, mine, lost } = droppedBySwitch(result);
    const words = droppedWords(count, mine.length, lost);
    if (words && "notice" in words) {
      setNotice(problem ? `${problem} ${words.notice}` : words.notice);
      return;
    }
    if (problem) setNotice(problem);
    if (!words) return;
    const key = workspace + ":orchestrator";
    setConfirmation({
      title: words.title,
      detail: words.detail,
      action: "Put back",
      run: () => {
        for (const message of mine) restoreDraft(key, message, true);
        input.current?.focus();
      },
    });
  };
  const loopNavigation = useRef({
    destination,
    section,
    narrow,
    threads: view.threads,
  });
  loopNavigation.current = {
    destination,
    section,
    narrow,
    threads: view.threads,
  };
  /** The thread whose setup card, just raised, the inspector brings into view and focuses:
   * the inspector opens at its top, with the card's buttons below the fold. */
  const [revealSetup, setRevealSetup] = useState<string>();
  useEffect(() => {
    if (!revealSetup) return;
    const card = [
      ...document.querySelectorAll<HTMLElement>(
        "#twr-inspector .attention-loop-setup",
      ),
    ].find((node) => node.dataset.thread === revealSetup);
    if (!card) return;
    card.scrollIntoView({ block: "nearest", behavior: scrollBehavior() });
    card.focus({ preventScroll: true });
    setRevealSetup(undefined);
  }, [revealSetup, view.attention, selected]);
  /** Selects thread `id` and brings its inspector's Loops section into view. */
  const showLoop = useCallback((id: string) => {
    setSelected(id);
    setLoopFocus(id);
  }, []);
  /** `loop.request` for a loop of either kind; says what came of it: the loop started (with
   * what it runs on), or its setup card is up and brought into view. */
  const requestLoop = useCallback(
    async (request: ReviewRequest | ImplementRequest): Promise<boolean> => {
      try {
        liveAnswerCheck();
        const result = await rpc("loop.request", request);
        const thread = request.thread;
        const nav = loopNavigation.current;
        const found = nav.threads.find((t) =>
          [t.id, t.name, ...(t.aliases || [])].includes(thread),
        );
        const name = found?.name || thread;
        if (result?.status === "started") {
          // What it runs on, as the hub tells the orchestrator: the models stay in sight.
          const detail = await rpc("loop.get", { thread }).catch(
            () => undefined,
          );
          const words = startedWords(detail?.started, found);
          const line = words || result.loop?.line;
          setNotice(
            startedNotice(
              name,
              request.kind,
              line,
              request.kind === "review" && !!request.once,
            ),
          );
        } else if (result?.status === "needs_setup") {
          // The card is the user's to answer: bring it into view, never answer it here.
          if (!found) setSection("attention");
          else if (nav.section === "chat" && nav.destination === found.id) {
            // The conversation shows its thread's requests above the transcript.
          } else if (nav.narrow) setSection("attention");
          else {
            setSelected(found.id);
            setRevealSetup(found.id);
          }
          setNotice(
            request.kind === "implement" && request.task
              ? `Choose ${name}'s loop settings on its setup card: it holds your task until you answer.`
              : `Choose ${name}'s loop settings on its setup card.`,
          );
        }
        return true;
      } catch (error) {
        fail(error);
        return false;
      }
    },
    [liveAnswerCheck, rpc, fail],
  );
  const startReview = useCallback(
    (thread: string, options: Omit<ReviewRequest, "thread" | "kind"> = {}) =>
      requestLoop({ thread, kind: "review", ...options }),
    [requestLoop],
  );
  const startImplement = useCallback(
    (thread: string, options: Omit<ImplementRequest, "thread" | "kind"> = {}) =>
      requestLoop({ thread, kind: "implement", ...options }),
    [requestLoop],
  );
  const controlLoop = useCallback(
    async (thread: string, action: LoopControlAction): Promise<boolean> => {
      try {
        liveAnswerCheck();
        const result = await rpc("loop.control", { thread, action });
        announce(
          result?.running === false
            ? "The loop stopped"
            : `Loop ${action === "skip_to_verify" ? "skips to verify" : action === "pause" ? "paused" : action === "resume" ? "resumed" : action}`,
        );
        return true;
      } catch (error) {
        fail(error);
        return false;
      }
    },
    [liveAnswerCheck, rpc, fail],
  );
  const loopActions = useMemo<LoopActions>(
    () => ({
      rpc,
      fail,
      access: loopAccess({ scopes: deviceScopes, connected }),
      offerReview,
      catalog: modelCatalog,
      startReview,
      startImplement,
      control: controlLoop,
      openEditor: setLoopEditor,
      confirm: setConfirmation,
      settingsVersion: loopSettingsVersion,
      settingsChanged: () => setLoopSettingsVersion((n) => n + 1),
    }),
    [
      rpc,
      fail,
      deviceScopes,
      connected,
      offerReview,
      modelCatalog,
      startReview,
      startImplement,
      controlLoop,
      loopSettingsVersion,
    ],
  );
  const earlierTarget = target?.id;
  const earlier = useCallback(async () => {
    if (
      !earliestTurn ||
      earliestTurn <= 1 ||
      !earlierTarget ||
      !connected ||
      earlierBusy
    )
      return;
    const generation = transcriptGeneration.current;
    if (earlierRequest.current === generation) return;
    earlierRequest.current = generation;
    setEarlierBusy(true);
    setEarlierError("");
    try {
      let page = await rpc("thread.transcript", {
        thread: earlierTarget,
        turn: earliestTurn - 1,
        limit: 500,
      });
      if (generation !== transcriptGeneration.current) return;
      const more: HubEvent[] = [...page.events];
      while (page.more) {
        page = await rpc("thread.transcript", {
          thread: earlierTarget,
          turn: earliestTurn - 1,
          since_seq: page.next,
          limit: 500,
        });
        if (generation !== transcriptGeneration.current) return;
        more.push(...page.events);
      }
      if (generation !== transcriptGeneration.current) return;
      setEvents((old) => mergeEvents(old, more));
      setEarliestTurn(earliestTurn - 1);
    } catch (e) {
      if (generation === transcriptGeneration.current)
        setEarlierError(errorMessage(e));
    } finally {
      if (generation === transcriptGeneration.current) {
        earlierRequest.current = undefined;
        setEarlierBusy(false);
      }
    }
  }, [earliestTurn, earlierTarget, connected, earlierBusy, rpc]);
  useEffect(() => {
    if (
      !connected ||
      transcriptLoading ||
      transcriptError ||
      earlierBusy ||
      earlierError ||
      !earliestTurn ||
      earliestTurn <= 1 ||
      liveTranscript.current !== earlierTarget ||
      activeSubscription.current !== String(transcriptGeneration.current)
    )
      return;
    const blocks = blocksOf(events);
    // Continue independently until the latest user message is known. Preserve
    // the bounded short-conversation context lookup, after subscribing as well.
    if (
      !blocks.some((block) => block.kind === "user") ||
      (recentTurn.current != null &&
        recentTurn.current - earliestTurn < 3 &&
        blocks.reduce((sum, block) => sum + block.text.length, 0) < 3000)
    )
      void earlier();
  }, [
    connected,
    transcriptLoading,
    transcriptError,
    earlierBusy,
    earlierError,
    earliestTurn,
    earlierTarget,
    events,
    earlier,
  ]);
  const setupOrchestrator = useCallback(() => actionRef.current("orch"), []);
  useEffect(() => {
    setPaletteIndex(0);
  }, [query]);
  useEffect(() => {
    document
      .querySelector<HTMLElement>("[data-palette-active=true]")
      ?.scrollIntoView({ block: "nearest" });
  }, [paletteIndex]);
  // Orchestrator access only where the hub reports a level: an older hub has neither.
  const hasAccess = accessLevel(info?.orchestrator?.access) !== undefined;
  // The palette lists the app's actions; the CLI's own commands come when the search names
  // one, or when Show CLI commands is on. An action that asks for an id no screen shows (an
  // event, a device, a job) waits for a search too: the screen that has the id offers it.
  // Updates are the update notice's and Settings'.
  const [paletteCli, setPaletteCli] = useState(false);
  const appCommands = useMemo(
    () =>
      commands.filter(
        (c) => (c.id !== "access" || hasAccess) && c.id !== "app-update",
      ),
    [commands, hasAccess],
  );
  const asksForId = (c: Command) =>
    c.fields.some(
      (f) =>
        f.required &&
        f.initial == null &&
        !f.options &&
        /(^|_)id$|^job$/.test(f.key),
    );
  const searching = query.trim().toLowerCase();
  const paletteMatches = (c: Command) =>
    (c.title + " " + c.group + " " + c.id + " " + (c.cli?.join(" ") || ""))
      .toLowerCase()
      .includes(searching);
  const matching = [
    ...appCommands.filter(
      (c) => paletteMatches(c) && (searching || !asksForId(c)),
    ),
    ...(paletteCli || searching
      ? (permitted("terminal") ? cliCommands : []).filter(paletteMatches)
      : []),
  ];
  // A thread's conversation: its colour, and the ink its name is written in ("To:").
  const rootStyle = target
    ? ({
        "--destination": destination ? target.accent : "var(--accent)",
        ...(destination && parseHex(target.accent)
          ? {
              "--destination-ink-light": threadInk(target.accent, "light"),
              "--destination-ink-dark": threadInk(target.accent, "dark"),
              "--destination-ink-omarchy": omarchyInkVar(target.accent),
            }
          : {}),
      } as CSSProperties)
    : {};
  const openShell = () =>
    void openTerminal({
      shell: true,
      cwd: localWorkingDirectory(target, homePath) || undefined,
    });
  const has = (id: string) => commands.some((c) => c.id === id);
  /** The status strip's notices, the most pressing first: the connection, offline, a
   * version mismatch, the host's (an update), then the assistance notices. */
  const savedOffline = !connected
    ? journal?.snapshot.workspaces[workspace]
    : undefined;
  const offlineWords = savedOffline
    ? `Offline · saved ${new Date(savedOffline.savedAt).toLocaleString()}. Requests need a live connection before you can answer.`
    : "";
  const connectionNotice = !!(connectionError || connecting);
  const noInternet = hubOffline(view.attention);
  // The host reconnecting on its own (its error names the hub's socket): news, not alarm.
  const reconnecting = !connecting && !!connectionWords(connectionError).detail;
  // The app's engine against this hub's (`desktop.paths`, `hub.info`) and the other running
  // workspaces' hubs (`engineHubs`): after an upgrade each keeps its engine until stopped.
  const appEngine = {
    version: String(paths?.version ?? ""),
    build: paths?.build,
  };
  const currentStale: EngineHub | undefined = paths?.versionMismatch
    ? {
        workspace,
        difference: paths.engineDifference === "build" ? "build" : "version",
        version: String(paths.hubVersion ?? ""),
        build: paths.hubBuild,
      }
    : undefined;
  const otherStale = staleHubs.filter((hub) => hub.workspace !== workspace);
  const engineWords = engineNotice(
    appEngine,
    [...(currentStale ? [currentStale] : []), ...otherStale],
    workspace,
  );
  const notices: StripItem[] = [
    ...(connectionNotice
      ? [
          {
            key: "connection",
            role:
              connecting || reconnecting
                ? ("status" as const)
                : ("alert" as const),
            tone: connectionError ? ("warning" as const) : undefined,
            busy: connecting || reconnecting,
            icon:
              connecting || reconnecting ? (
                <Spinner />
              ) : (
                <AlertCircle size={15} />
              ),
            // What this device saved shows meanwhile: one notice says both.
            content: (
              <>
                {connecting ? (
                  "Connecting to your workspace…"
                ) : (
                  <span title={connectionWords(connectionError).detail}>
                    {connectionWords(connectionError).text}
                  </span>
                )}
                {offlineWords && <p>{offlineWords}</p>}
              </>
            ),
            actions: !connecting && (
              <button
                onClick={() =>
                  void connect(workspace, { byId: workspaceHeld.current })
                }
              >
                Reconnect
              </button>
            ),
          },
        ]
      : []),
    ...(offlineWords && !connectionNotice
      ? [
          {
            key: "offline",
            role: "status" as const,
            tone: "offline" as const,
            content: offlineWords,
          },
        ]
      : []),
    // The hub's machine lost its internet connection (twr-hub `hub::net`): its own notice,
    // while it is open.
    ...(connected && noInternet
      ? [
          {
            key: "no-internet",
            role: "status" as const,
            tone: "warning" as const,
            icon: <WifiOff size={15} />,
            content: offlineNoticeText(
              noInternet,
              offlineThreads(view.attention),
            ),
          },
        ]
      : []),
    ...(engineWords
      ? [
          {
            key: "version",
            tone: "warning" as const,
            icon: <AlertCircle size={15} />,
            content: engineWords,
            actions: (
              <>
                {currentStale && (
                  <button onClick={() => action("hub-stop")}>Stop hub…</button>
                )}
                {otherStale.length > 0 && (
                  <button onClick={() => cliAction("hub stop", { all: true })}>
                    Stop all hubs…
                  </button>
                )}
              </>
            ),
          },
        ]
      : []),
    // A decision first (the suggestions consent), then news; the storage warning,
    // which can stand for as long as the app runs, never hides either.
    ...(section === "chat" && assistance.needsDisclosure
      ? [
          {
            key: "assistance-disclosure",
            content: (
              <AssistanceNotice
                settings={assistance.settings}
                acknowledge={assistance.acknowledge}
                disable={() => {
                  void Promise.all([
                    hostApi.configSet(["tui"], "suggest", false),
                    hostApi.configSet(["tui"], "summaries", false),
                  ])
                    .then(() => setRefresh((n) => n + 1))
                    .catch(fail);
                }}
              />
            ),
          },
        ]
      : []),
    ...(hostNotices || []),
    ...(offlineNotice
      ? [
          {
            key: "offline-notice",
            role: "status" as const,
            tone: "offline" as const,
            content: offlineNotice,
          },
        ]
      : []),
    ...(section === "chat" && assistance.notice
      ? [
          {
            key: "assistance",
            role: "status" as const,
            content: assistance.notice,
            actions: (
              <>
                <button onClick={assistance.retry}>Retry assistance</button>
                <button
                  onClick={assistance.clearNotice}
                  aria-label="Dismiss assistance notice"
                  title="Dismiss"
                >
                  <X size={12} />
                </button>
              </>
            ),
          },
        ]
      : []),
  ];
  /** The conversation's less common actions: its "⋯" menu (in the topbar on a phone). */
  const conversationMenu: MenuItem[] =
    section !== "chat"
      ? []
      : [
          {
            key: "tools",
            label: "Show tool calls",
            icon: <Wrench size={16} aria-hidden="true" />,
            pressed: showTools,
            onSelect: () => setShowTools((v) => !v),
          },
          {
            key: "reasoning",
            label: "Show reasoning",
            icon: <Eye size={16} aria-hidden="true" />,
            pressed: showThinking,
            onSelect: () => setShowThinking((v) => !v),
          },
          ...(target
            ? [
                {
                  key: "export",
                  label: "Export conversation",
                  icon: <Download size={16} aria-hidden="true" />,
                  onSelect: () => void exportConversation(),
                },
              ]
            : []),
          ...(has(destination ? "model" : "orch")
            ? [
                {
                  key: "model",
                  label: "Model & runtime…",
                  icon: <Cpu size={16} aria-hidden="true" />,
                  dialog: true,
                  // The composer's model picker, the one place for its model and
                  // effort (and a move to another runtime); before there is a thread to
                  // pick for (no orchestrator yet), the form.
                  disabled: !!target && (!connected || !permitted("operate")),
                  onSelect: () =>
                    target
                      ? openModelPicker()
                      : action(
                          destination ? "model" : "orch",
                          destination ? { thread: destination } : {},
                          { fixed: true },
                        ),
                },
              ]
            : []),
          {
            key: "usage",
            label: "Usage limits",
            icon: <Gauge size={16} aria-hidden="true" />,
            disabled: !connected,
            onSelect: () => setUsagePanel(true),
          },
          ...(destination && target && !target.is_orchestrator
            ? threadMenu(target.id).map((item, i) => ({
                ...item,
                group: i === 0,
              }))
            : []),
        ];
  /** A thread's less common actions, each opening its form (the hub confirms). */
  function threadMenu(thread: string, hints = false): MenuItem[] {
    const entries: [string, string, string, ReactNode][] = [
      [
        "rename",
        "Rename…",
        "",
        <Pencil size={16} aria-hidden="true" key="i" />,
      ],
      [
        "park",
        "Park…",
        "Stop it and free its worktree; keep the branch.",
        <CirclePause size={16} aria-hidden="true" key="i" />,
      ],
      [
        "trim",
        "Trim…",
        "Delete its build output.",
        <Scissors size={16} aria-hidden="true" key="i" />,
      ],
      [
        "compact",
        "Compact…",
        "Summarize its context to free space.",
        <Shrink size={16} aria-hidden="true" key="i" />,
      ],
      [
        "delete",
        "Move to trash…",
        "Recoverable from Trash for a while.",
        <Trash2 size={16} aria-hidden="true" key="i" />,
      ],
    ];
    return entries
      .filter(([id]) => has(id) && (hints ? id !== "rename" : id !== "trim"))
      .map(([id, label, hint, icon]) => ({
        key: id,
        label,
        icon,
        hint: hints ? hint : undefined,
        dialog: true,
        danger: id === "delete",
        onSelect: () => action(id, { thread }, { fixed: true }),
      }));
  }
  const shell = (
    <div className={`app ${sidebar ? "" : "sidebar-hidden"}`} style={rootStyle}>
      <button
        type="button"
        className="skip-link"
        onClick={() => {
          const composer = input.current;
          if (composer && !composer.disabled && section === "chat")
            composer.focus();
          else document.getElementById("twr-main")?.focus();
        }}
      >
        Skip to {section === "chat" ? "message composer" : "main content"}
      </button>
      <button
        className="sidebar-backdrop"
        aria-label="Close navigation"
        tabIndex={-1}
        onClick={() => setSidebar(false)}
        style={{ display: sidebar ? undefined : "none" }}
      />
      <aside
        className="sidebar"
        id="twr-sidebar"
        ref={sidebarRef}
        aria-label={sidebarModal ? "Navigation" : "Sidebar"}
        role={sidebarModal ? "dialog" : undefined}
        aria-modal={sidebarModal ? true : undefined}
        onClick={(event) => {
          if (
            window.innerWidth <= 800 &&
            (event.target as HTMLElement).closest(
              ".primary-nav button,.thread-card,.workspace-orchestrator,.workspace-thread,.sidebar-secondary button,.sidebar-footer button",
            )
          )
            setSidebar(false);
        }}
      >
        <PaneResize pane="sidebar" />
        <div className="brand drag-region">
          <span className="wordmark">
            twr<span>_</span>
          </span>
          <button
            className="icon-button no-drag"
            aria-label="Hide sidebar"
            aria-controls="twr-sidebar"
            aria-expanded={true}
            title="Hide sidebar"
            onClick={() => setSidebar(false)}
          >
            <PanelLeftClose size={16} />
          </button>
        </div>
        <nav className="primary-nav" aria-label="Primary">
          <button
            className={section === "attention" ? "active" : ""}
            aria-current={section === "attention" ? "page" : undefined}
            onClick={() => setSection("attention")}
          >
            <Bell size={17} />
            Needs you
            {view.attention.length > 0 && (
              <>
                {" "}
                <span className="count attention-count">
                  {view.attention.length}
                </span>
              </>
            )}
          </button>
          <button
            className={section === "grid" ? "active" : ""}
            aria-current={section === "grid" ? "page" : undefined}
            onClick={() => setSection("grid")}
          >
            <LayoutGrid size={17} />
            Thread grid <span className="count">{workers.length}</span>
          </button>
        </nav>
        <div className="threads-heading">
          <span role="heading" aria-level={2} id="twr-workspaces-heading">
            Workspaces
          </span>
          <div>
            <button
              className={`icon-button ${focus ? "on" : ""}`}
              title="Only active threads"
              aria-label="Toggle focus filter"
              aria-pressed={focus}
              onClick={() => setFocus((v) => !v)}
            >
              <Filter size={13} />
            </button>
          </div>
        </div>
        <div
          className="workspace-tree"
          aria-labelledby="twr-workspaces-heading"
          role="group"
        >
          {entries.map((entry) => {
            const shut = collapsed.includes(entry.id);
            const headingId = `twr-ws-${entry.id}`;
            const status =
              entry.running === false
                ? "hub not running"
                : [
                    entry.waiting ? `${entry.waiting} waiting on you` : "",
                    entry.working ? `${entry.working} working` : "",
                  ]
                    .filter(Boolean)
                    .join(", ") || (entry.stale ? "not refreshed" : "idle");
            const talkingToOrchestrator =
              entry.current && section === "chat" && !destination;
            return (
              <section
                key={entry.id}
                className={`workspace-entry ${entry.current ? "current" : ""} ${entry.running === false ? "stopped" : ""}`}
                data-workspace={entry.id}
                aria-labelledby={headingId}
              >
                <div className="workspace-entry-head">
                  <button
                    className="workspace-toggle"
                    id={headingId}
                    aria-expanded={!shut}
                    aria-current={entry.current ? "true" : undefined}
                    title={`${entry.name}: ${status}`}
                    onClick={() => toggleCollapsed(entry.id)}
                  >
                    {shut ? (
                      <ChevronRight size={14} aria-hidden="true" />
                    ) : (
                      <ChevronDown size={14} aria-hidden="true" />
                    )}
                    <span className="workspace-name">{entry.name}</span>
                    <span className="visually-hidden">, {status}</span>
                    <span className="workspace-badges" aria-hidden="true">
                      {entry.running === false ? (
                        <span className="workspace-stopped">○</span>
                      ) : (
                        <>
                          {entry.waiting > 0 && (
                            <span className="workspace-waiting">
                              ⚠{entry.waiting}
                            </span>
                          )}
                          {entry.working > 0 && (
                            <span className="workspace-working">
                              ●{entry.working}
                            </span>
                          )}
                        </>
                      )}
                    </span>
                  </button>
                  <button
                    className="icon-button"
                    aria-label={
                      entry.current
                        ? "New thread"
                        : `New thread in ${entry.name}`
                    }
                    title={`New thread in ${entry.name}`}
                    disabled={!permitted("operate")}
                    onClick={() =>
                      openIn(entry.id, undefined, false, () =>
                        actionRef.current("new"),
                      )
                    }
                  >
                    <Plus size={15} />
                  </button>
                </div>
                {!shut && (
                  <>
                    <button
                      className={`workspace-orchestrator ${talkingToOrchestrator ? "active" : ""}`}
                      aria-current={talkingToOrchestrator ? "page" : undefined}
                      onClick={() => openIn(entry.id)}
                    >
                      <MessageSquare size={15} />
                      Orchestrator
                    </button>
                    {entry.current && !connecting ? (
                      <>
                        <div
                          className="thread-list"
                          role="list"
                          aria-label={`Threads in ${entry.name}`}
                          onMouseEnter={() => setHovering(true)}
                          onMouseLeave={() => setHovering(false)}
                        >
                          {visible.map((thread) => (
                            <ThreadCard
                              listItem
                              key={thread.id}
                              thread={thread}
                              items={attentionFor(thread.id)}
                              dived={destination === thread.id}
                              selected={selected === thread.id}
                              pinned={pins.includes(thread.id)}
                              onSelect={selectThread}
                              onOpen={openThread}
                              onLoop={showLoop}
                              offer={offersReview(
                                thread,
                                offerReview,
                                view.attention,
                              )}
                            />
                          ))}
                          {!visible.length && (
                            <p className="sidebar-empty" role="listitem">
                              {connecting
                                ? "Connecting…"
                                : workers.length
                                  ? "No threads match your filters."
                                  : "Threads appear here as your agents start working."}
                            </p>
                          )}
                        </div>
                        {workers.some((t) => t.status === "parked") && (
                          <button
                            className="parked-toggle"
                            aria-pressed={parked}
                            onClick={() => setParked((v) => !v)}
                          >
                            {parked
                              ? "Hide parked"
                              : `${workers.filter((t) => t.status === "parked").length} parked threads hidden`}
                          </button>
                        )}
                      </>
                    ) : (
                      <ul
                        className="workspace-peek"
                        aria-label={`Threads in ${entry.name}`}
                      >
                        {entry.threads.map((thread) => (
                          <li key={thread.id}>
                            <button
                              className="workspace-thread"
                              style={threadStyle(thread.accent)}
                              title={`${thread.name} in ${entry.name}: ${thread.status_label || thread.status}. ${document.documentElement.dataset.mobile === "true" ? "Double-click" : "Click"} to talk to it.`}
                              onClick={(event) =>
                                openIn(
                                  entry.id,
                                  thread.id,
                                  document.documentElement.dataset.mobile !==
                                    "true" || event.detail > 1,
                                )
                              }
                            >
                              {thread.accent && (
                                <span
                                  className="thread-color-dot"
                                  aria-hidden="true"
                                />
                              )}
                              <span className="workspace-thread-name">
                                {thread.name}
                              </span>
                              <span className="visually-hidden">, </span>
                              <span
                                className={`thread-status status-${thread.status}`}
                              >
                                {thread.status_label || thread.status}
                              </span>
                            </button>
                          </li>
                        ))}
                        {entry.more > 0 && (
                          <li>
                            <button
                              className="workspace-thread workspace-more"
                              onClick={() =>
                                openIn(entry.id, undefined, false, () =>
                                  setSection("grid"),
                                )
                              }
                            >
                              +{entry.more} more
                            </button>
                          </li>
                        )}
                      </ul>
                    )}
                  </>
                )}
              </section>
            );
          })}
          <button
            className="workspace-add"
            aria-haspopup="dialog"
            onClick={() => setWorkspaceModal(true)}
          >
            <Plus size={14} />
            New workspace
          </button>
        </div>
        <details className="sidebar-secondary manage-nav">
          <summary>Manage</summary>
          <nav aria-label="Manage">
            {visibleNav
              .filter((n) => n.id !== "settings")
              .map((n) => (
                <button
                  key={n.id}
                  aria-current={
                    navSection(section) === n.id ? "page" : undefined
                  }
                  onClick={() => setSection(n.id)}
                >
                  <n.icon size={15} />
                  {n.label}
                </button>
              ))}
            <button
              aria-current={section === "decisions" ? "page" : undefined}
              onClick={() => setSection("decisions")}
            >
              <CheckCircle2 size={15} />
              Decisions
            </button>
          </nav>
        </details>
        <div className="sidebar-footer">
          <button
            aria-haspopup="dialog"
            onClick={() => {
              setQuery("");
              setPalette(true);
            }}
          >
            <Search size={15} />
            Commands
            <span className="key-hint" aria-hidden="true">
              {document.documentElement.dataset.platform === "darwin"
                ? "⌘K"
                : "Ctrl K"}
            </span>
          </button>
          <button
            aria-current={
              navSection(section) === "settings" ? "page" : undefined
            }
            onClick={() => setSection("settings")}
          >
            <Settings2 size={15} />
            Settings
          </button>
          <div className="connection-status">
            <span
              className={`status-dot ${connected ? "online" : ""}`}
              aria-hidden="true"
            />
            {connected
              ? "Hub connected"
              : connecting
                ? "Connecting…"
                : "Disconnected"}
            <span>v{paths?.version || "0.7.0"}</span>
          </div>
        </div>
      </aside>
      <main className="main-shell" id="twr-main" tabIndex={-1}>
        <header className="topbar drag-region">
          <div className="topbar-left">
            {!sidebar && (
              <button
                className="icon-button"
                aria-label="Show sidebar"
                aria-controls="twr-sidebar"
                aria-expanded={false}
                title="Show sidebar"
                onClick={() => setSidebar(true)}
              >
                <PanelLeftOpen size={18} />
              </button>
            )}
            {destination && section === "chat" && (
              <button
                className="icon-button mobile-back-button"
                aria-label="Return to orchestrator"
                title="Return to orchestrator"
                onClick={() => setDestination(undefined)}
              >
                <ArrowLeft size={18} />
              </button>
            )}
            <span className="workspace-breadcrumb">
              {labelOf(workspaces, workspace)}
            </span>
            <ChevronRight size={13} />
            <span className="visually-hidden">,</span>
            <span className="topbar-title">
              {destination
                ? target?.name
                : section === "chat"
                  ? "Orchestrator"
                  : sectionTitle(section)}
              {section === "chat" && target && (
                <small className="mobile-runtime">
                  {target.runtime} ·{" "}
                  {target.model_actual || target.model || "default model"}
                </small>
              )}
            </span>
            {connected && (
              <span
                className="live-indicator"
                title="Hub connected"
                role="img"
                aria-label="Live connection"
              >
                <span />
              </span>
            )}
          </div>
          {headerAccessory && (
            <div className="topbar-accessory">{headerAccessory}</div>
          )}
          <div className="topbar-actions">
            <button
              className="icon-button"
              aria-label="Search conversations"
              title="Search conversations (⌘/Ctrl F)"
              disabled={!connected}
              onClick={() => setSearchOpen(true)}
            >
              <Search size={17} />
            </button>
            <button
              className="icon-button"
              aria-label="Open shell"
              disabled={!permitted("terminal")}
              title={
                !permitted("terminal")
                  ? "This device has no terminal access"
                  : "Open shell"
              }
              onClick={openShell}
            >
              <TerminalSquare size={17} />
            </button>
            <ActionsMenu
              // A phone hides the conversation's header: its actions menu shows here,
              // with New thread and Open shell, whose own buttons a phone hides.
              className="conversation-menu"
              label="More actions"
              items={[
                ...conversationMenu,
                {
                  key: "new",
                  label: "New thread",
                  icon: <Plus size={16} aria-hidden="true" />,
                  dialog: true,
                  disabled: !permitted("operate"),
                  group: conversationMenu.length > 0,
                  onSelect: () => action("new"),
                },
                {
                  key: "shell",
                  label: "Open shell",
                  icon: <TerminalSquare size={16} aria-hidden="true" />,
                  disabled: !permitted("terminal"),
                  onSelect: openShell,
                },
              ]}
            />
            <button
              className="topbar-new-thread"
              aria-label="New thread"
              title="New thread"
              disabled={!permitted("operate")}
              onClick={() => action("new")}
            >
              <Plus size={14} aria-hidden="true" />
              {/* Icon alone in a narrow window (style.css); the button keeps its name. */}
              <span className="topbar-new-thread-label">New thread</span>
            </button>
          </div>
        </header>
        <StatusStrip items={notices} />
        <div className="work-area">
          <div className="content-column">
            {section === "chat" && (
              <>
                <header className="conversation-heading">
                  <div>
                    {destination && (
                      <button
                        className="icon-button"
                        aria-label="Back to orchestrator"
                        title="Back to orchestrator"
                        onClick={() => setDestination(undefined)}
                      >
                        <ArrowLeft size={17} />
                      </button>
                    )}
                    <span
                      className={`destination-symbol ${destination ? "worker" : ""}`}
                      aria-hidden="true"
                    >
                      {destination ? (
                        <ArrowUpRight size={18} />
                      ) : (
                        <Asterisk size={20} />
                      )}
                    </span>
                    <div>
                      <h1>{destination ? target?.name : "Orchestrator"}</h1>
                      <p>
                        {target
                          ? `${target.runtime}${target.account ? " · " + target.account : ""} · ${target.model_actual || target.model || "default model"}${target.effort ? " · " + target.effort : ""}`
                          : "One conversation for all your coding agents."}
                      </p>
                    </div>
                  </div>
                  <div className="conversation-actions">
                    <ReadAloudControl
                      key={workspace}
                      host={hostApi}
                      rpc={rpc}
                      workspace={workspace}
                      connected={connected}
                    />
                    <UsageButton
                      // Each workspace's limits from its own hub: a switch starts afresh.
                      // (Its own key: the read-aloud control beside it is keyed by workspace.)
                      key={`usage:${workspace}`}
                      rpc={rpc}
                      revision={usageRevision}
                      connected={connected}
                      onOpenPage={() => setSection("usage")}
                    />
                    {destination &&
                      target &&
                      document.documentElement.dataset.mobile !== "true" && (
                        <button
                          ref={detailsToggle}
                          className={`icon-button ${selected === target.id ? "on" : ""}`}
                          aria-label={
                            selected === target.id
                              ? "Hide thread details"
                              : "Show thread details"
                          }
                          title={
                            selected === target.id
                              ? "Hide thread details"
                              : "Show thread details"
                          }
                          aria-expanded={selected === target.id}
                          aria-controls="twr-inspector"
                          onClick={() =>
                            setSelected((id) =>
                              id === target.id ? undefined : target.id,
                            )
                          }
                        >
                          {selected === target.id ? (
                            <PanelRightClose size={16} />
                          ) : (
                            <PanelRightOpen size={16} />
                          )}
                        </button>
                      )}
                    <ActionsMenu
                      label="Conversation actions"
                      items={conversationMenu}
                    />
                  </div>
                </header>
                <div
                  className="conversation-attention"
                  ref={scrollCue}
                  role={
                    view.attention.some(
                      (a) => a.thread === "hub" || a.thread === target?.id,
                    )
                      ? "region"
                      : undefined
                  }
                  aria-label="Requests for this conversation"
                >
                  {view.attention
                    .filter(
                      (a) => a.thread === "hub" || a.thread === target?.id,
                    )
                    .map((item) => (
                      <AttentionCard
                        key={item.attn_id + ":" + item.revision}
                        item={item}
                        thread={view.threads.find((t) => t.id === item.thread)}
                        readOnly={!connected || !permitted("operate")}
                        onRespond={respond}
                        onDismiss={dismissAttention}
                        rpc={rpc}
                        fail={fail}
                      />
                    ))}
                </div>
                <Conversation
                  key={target?.id || "orchestrator"}
                  events={presentedEvents}
                  showTools={showTools}
                  showThinking={showThinking}
                  loading={transcriptLoading && !presentedEvents.length}
                  error={transcriptError || earlierError}
                  earlier={
                    earliestTurn && earliestTurn > 1 ? earlier : undefined
                  }
                  earlierBusy={earlierBusy}
                  target={target}
                  working={working}
                  animate={animate}
                  threads={view.threads}
                  onSetup={setupOrchestrator}
                  connected={connected}
                  summaries={assistance.summaries}
                  onError={fail}
                  sentImage={uploads.sentImage}
                  onVisibleRoutines={setVisibleRoutines}
                  offer={
                    destination &&
                    target &&
                    offersReview(target, offerReview, view.attention)
                      ? target
                      : undefined
                  }
                />
                {!destination && workers.some((t) => t.last_report) && (
                  <details className="reports">
                    <summary>
                      Latest thread reports{" "}
                      <span>{workers.filter((t) => t.last_report).length}</span>
                    </summary>
                    {workers
                      .filter((t) => t.last_report)
                      .map((t) => (
                        <div className="report-row" key={t.id}>
                          <button
                            aria-controls="twr-inspector"
                            onClick={() => setSelected(t.id)}
                          >
                            <span
                              className="thread-ink"
                              style={threadStyle(t.accent)}
                            >
                              {t.name}
                            </span>
                            <span className="visually-hidden">: </span>
                            <span>{t.last_report.summary}</span>
                            <ArrowUpRight size={14} />
                          </button>
                          <LoopEndedLine thread={t} />
                          {offersReview(t, offerReview, view.attention) && (
                            <ReviewLoopOffer thread={t} />
                          )}
                        </div>
                      ))}
                  </details>
                )}
                <Outbox
                  journal={journal}
                  workspace={workspace}
                  connected={connected}
                  threads={view.threads}
                  onSent={(result) => {
                    setQueueRefresh((n) => n + 1);
                    const back = [
                      ...(result.restored_drafts || []),
                      ...(result.restored_draft ? [result.restored_draft] : []),
                    ];
                    for (const restored of journal?.claim(back) || [])
                      restoreDraft(restored.key, restored.text);
                  }}
                  onCopy={(message) => {
                    const key =
                      message.workspace +
                      ":" +
                      (message.method === "say"
                        ? "orchestrator"
                        : message.params.thread);
                    restoreDraft(key, messageDraft(message));
                  }}
                />
                {queued.length > 0 && (
                  <section className="queue" aria-label="Queued messages">
                    <div className="eyebrow">
                      QUEUED MESSAGES · {queueInfo.total || queued.length}
                      {queueInfo.held ? " · Held after a failure" : ""}
                    </div>
                    {queued.map((message, i) => (
                      <div
                        className="queued-message"
                        key={message.ref || message.id || i}
                      >
                        <QueuedText
                          text={
                            message.prompt ||
                            message.message ||
                            JSON.stringify(message)
                          }
                        />
                        <button
                          disabled={
                            !message.mine || queueBusy.includes(message.ref)
                          }
                          onClick={() => void takeBack(message)}
                        >
                          Take back
                        </button>
                        <button
                          disabled={i !== 0 || queueBusy.includes(message.ref)}
                          onClick={() => {
                            setConfirmation({
                              title: "Send this message now?",
                              detail:
                                "The running turn will be interrupted so this message can start.",
                              action: "Send now",
                              destructive: true,
                              run: () => void sendNow(message),
                            });
                          }}
                        >
                          Send now
                        </button>
                      </div>
                    ))}
                  </section>
                )}
                <div className="shell-runs">
                  {shellJobs.map((job) => (
                    <div key={job.job}>
                      <TerminalSquare size={12} />
                      <span>{job.command}</span>
                      <button
                        onClick={() => action("job-log", { job: job.job })}
                      >
                        Output
                      </button>
                      <button
                        onClick={() => action("job-cancel", { job: job.job })}
                      >
                        Stop…
                      </button>
                      <button
                        aria-label={`Hide shell command ${job.command}`}
                        title="Hide"
                        onClick={() =>
                          setShellJobs((old) =>
                            old.filter((j) => j.job !== job.job),
                          )
                        }
                      >
                        <X size={12} />
                      </button>
                    </div>
                  ))}
                </div>
                {usagePanel && (
                  <UsagePanel
                    // Each workspace's limits from its own hub: a switch starts afresh.
                    key={`usage:${workspace}`}
                    rpc={rpc}
                    revision={usageRevision}
                    onClose={() => {
                      setUsagePanel(false);
                      input.current?.focus();
                    }}
                    onOpenPage={() => {
                      setUsagePanel(false);
                      setSection("usage");
                    }}
                  />
                )}
                <Composer
                  drafts={drafts}
                  draftKey={draftKey}
                  memory={composer}
                  input={input}
                  hostApi={hostApi}
                  rpc={rpc}
                  operate={permitted("operate")}
                  connected={connected}
                  journal={journal}
                  sending={sending}
                  workspace={workspace}
                  target={target}
                  destination={destination}
                  setDestination={setDestination}
                  orchestrator={orchestrator}
                  workers={workers}
                  slashCommands={composerCommands}
                  shellCwd={shellCwd}
                  assistance={assistance}
                  acceptSuggestion={acceptSuggestion}
                  onEdit={forgetAcceptedSuggestion}
                  send={send}
                  submitSlash={submitSlash}
                  sendAsLoop={
                    target && !target.is_orchestrator && destination
                      ? sendAsImplementation
                      : undefined
                  }
                  uploads={uploads}
                  submitVoice={submitVoice}
                  voiceHint={voiceHintWords}
                  spokenLately={spokenLately}
                  onDismissKeyboard={onDismissKeyboard}
                  fail={fail}
                  modelPicker={
                    <ModelPicker
                      target={target}
                      kind={target?.is_orchestrator ? "orchestrator" : "thread"}
                      catalog={modelCatalog}
                      rpc={rpc}
                      connected={connected}
                      operate={permitted("operate")}
                      // The local app has no device scopes: it is the user, with all of them.
                      admin={permitted("admin")}
                      confirm={setConfirmation}
                      withdraw={(asked) => {
                        if (confirmation !== asked) return false;
                        setConfirmation(undefined);
                        return true;
                      }}
                      fail={fail}
                      input={input}
                      queued={
                        destination
                          ? 0
                          : Number(queueInfo.total) || queued.length
                      }
                      switched={afterSwitch}
                      notify={setNotice}
                    />
                  }
                />
              </>
            )}
            {section === "grid" && (
              <div className="manager">
                <header className="section-heading">
                  <div>
                    <span className="eyebrow">Your agents</span>
                    <h1>Threads</h1>
                    <p>
                      Live work, clear outcomes, and the things waiting on you.
                    </p>
                  </div>
                </header>
                <div
                  className="manager-actions"
                  role="group"
                  aria-label="Thread filters"
                >
                  <button
                    className={focus ? "active" : ""}
                    aria-pressed={focus}
                    onClick={() => setFocus((v) => !v)}
                  >
                    <Filter size={14} />
                    Focus {focus ? "on" : "off"}
                  </button>
                  <button
                    aria-pressed={parked}
                    onClick={() => setParked((v) => !v)}
                  >
                    {parked ? "Hide" : "Show"} parked
                  </button>
                </div>
                <div className="thread-grid" role="list" aria-label="Threads">
                  {visible.map((t) => (
                    <ThreadCard
                      listItem
                      key={t.id}
                      thread={t}
                      items={attentionFor(t.id)}
                      dived={destination === t.id}
                      selected={selected === t.id}
                      pinned={pins.includes(t.id)}
                      onSelect={selectThread}
                      onOpen={openThread}
                      // A narrow window (a phone) has no sidebar list beside the grid: the
                      // grid is where its cards are, so they carry the loop chip and offer.
                      onLoop={narrow ? showLoop : undefined}
                      offer={
                        narrow && offersReview(t, offerReview, view.attention)
                      }
                      large
                    />
                  ))}
                </div>
                {!visible.length && (
                  <Empty
                    title="A little room for parallel work"
                    description="Start a thread on a repository, or ask your orchestrator to split up the work."
                  />
                )}
              </div>
            )}
            {section === "attention" && (
              <NeedsYouInbox
                source={{
                  hubId: hostId,
                  cached: !connected,
                  provisional:
                    !connected &&
                    !hasLiveSnapshot.current &&
                    !journal?.snapshot.workspaces[workspace],
                  updatedAt: !connected
                    ? journal?.snapshot.workspaces[workspace]?.savedAt
                    : undefined,
                  hubName:
                    hostId === "local"
                      ? "This computer"
                      : String(
                          inboxSources.find((source) => source.hubId === hostId)
                            ?.hubName ||
                            info?.hostname ||
                            hostId,
                        ),
                  workspace,
                  attention:
                    !connected && !hasLiveSnapshot.current
                      ? journal?.snapshot.workspaces[workspace]?.view
                          .attention || view.attention
                      : view.attention,
                  threads:
                    !connected && !hasLiveSnapshot.current
                      ? journal?.snapshot.workspaces[workspace]?.view.threads ||
                        view.threads
                      : view.threads,
                }}
                sources={inboxSources}
                refreshing={inboxRefreshing}
                onRefresh={() => void refreshInboxSources()}
                onOpenSource={(source) => {
                  if (source.hubId === hostId)
                    void connect(source.workspace, { byId: true }).then(() =>
                      setSection("attention"),
                    );
                  else
                    window.dispatchEvent(
                      new CustomEvent("twr:select-host", {
                        detail: {
                          hubId: source.hubId,
                          workspace: source.workspace,
                          attention: true,
                        },
                      }),
                    );
                }}
                renderItem={(item) => (
                  <AttentionCard
                    key={item.attn_id + ":" + item.revision}
                    item={item}
                    thread={view.threads.find(
                      (thread) => thread.id === item.thread,
                    )}
                    readOnly={!connected || !permitted("operate")}
                    onRespond={respond}
                    onDismiss={dismissAttention}
                    rpc={rpc}
                    fail={fail}
                  />
                )}
              />
            )}
            {section === "decisions" && (
              <div className="manager">
                <header className="section-heading">
                  <div>
                    <h1>Decision history</h1>
                    <p>{view.decisions_seen} recorded decisions</p>
                  </div>
                </header>
                <DataView
                  value={view.decisions.map(([gseq, event]) => ({
                    sequence: gseq,
                    ...event.data,
                  }))}
                />
                <button onClick={() => action("control")}>
                  Read older control history
                </button>
              </div>
            )}
            {!["chat", "grid", "attention", "decisions"].includes(section) && (
              <Manager
                key={workspace + ":" + section}
                section={section}
                canAdmin={permitted("admin")}
                workspace={workspace}
                refreshKey={refresh}
                orchestratorAccess={info?.orchestrator?.access}
                infoChanged={() => void refreshInfo().catch(() => {})}
                rpc={rpc}
                action={action}
                cliAction={cliAction}
                fail={fail}
                connected={connected}
              />
            )}
          </div>
          {selectedThread && (
            <aside
              className="inspector"
              id="twr-inspector"
              aria-label={`Thread details: ${selectedThread.name}`}
            >
              <PaneResize pane="inspector" />
              <header>
                <span className="eyebrow">Thread details</span>
                <button
                  className="icon-button"
                  aria-label="Close thread details"
                  title="Close thread details"
                  onClick={() => {
                    setSelected(undefined);
                    if (selected === destination && section === "chat")
                      detailsToggle.current?.focus();
                  }}
                >
                  <X size={17} />
                </button>
              </header>
              <div className="inspector-body">
                {notice && !error && noticeInInspector && (
                  // On a phone the inspector fills the screen under the header, where a
                  // toast would cover its close button: the notice takes its place in it.
                  <div role="status" className="inspector-notice">
                    <Check size={15} aria-hidden="true" />
                    <span>{notice}</span>
                    <button
                      className="icon-button"
                      aria-label="Dismiss notice"
                      title="Dismiss"
                      onClick={() => setNotice("")}
                    >
                      <X size={15} />
                    </button>
                  </div>
                )}
                <span className="thread-runtime">
                  {selectedThread.runtime} · {selectedThread.box_name}
                </span>
                <h2
                  className="thread-ink"
                  style={threadStyle(selectedThread.accent)}
                >
                  {selectedThread.name}
                </h2>
                <div
                  className={`thread-status status-${selectedThread.status}`}
                >
                  {statusIcon(selectedThread.status)}
                  {selectedThread.status_label || selectedThread.status}
                </div>
                <button
                  className="primary full-width"
                  onClick={() => {
                    setDestination(selectedThread.id);
                    setSection("chat");
                    setSelected(undefined);
                  }}
                >
                  <MessageSquare size={15} />
                  Talk to this thread
                </button>
                <button
                  className="full-width"
                  onClick={() =>
                    void openTerminal({
                      args: ["attach", selectedThread.id],
                      title: selectedThread.name,
                    })
                  }
                >
                  <TerminalSquare size={15} />
                  Attach agent terminal
                </button>
                <ThreadActions
                  thread={selectedThread}
                  has={has}
                  pinned={pins.includes(selectedThread.id)}
                  onPin={() => togglePin(selectedThread.id)}
                  action={action}
                  more={threadMenu(selectedThread.id, true)}
                />
                <div className="inspector-meta">
                  <span>Project</span>
                  <b>{selectedThread.project || "—"}</b>
                  <span>Model</span>
                  <span className="inspector-value">
                    <b>
                      {selectedThread.model_actual ||
                        selectedThread.model ||
                        "Default"}
                    </b>
                    {has("model") && (
                      <button
                        className="text-button"
                        aria-haspopup="dialog"
                        aria-label={`Change model of ${selectedThread.name}`}
                        onClick={() =>
                          // The conversation shown: its composer's model picker.
                          section === "chat" && target?.id === selectedThread.id
                            ? openModelPicker()
                            : action(
                                "model",
                                { thread: selectedThread.id },
                                { fixed: true },
                              )
                        }
                      >
                        Change…
                      </button>
                    )}
                  </span>
                  <label htmlFor="twr-inspector-mode">Permission mode</label>
                  <PermissionModePicker
                    id="twr-inspector-mode"
                    thread={selectedThread}
                    admin={permitted("admin")}
                    editable={has("mode") && connected && permitted("operate")}
                    rpc={rpc}
                    fail={fail}
                    onChanged={(label) =>
                      setNotice(`${selectedThread.name} now: ${label}.`)
                    }
                  />
                  <span>Worktree</span>
                  <button
                    className="text-button path"
                    title="Reveal worktree"
                    onClick={() =>
                      void hostApi
                        .reveal(
                          selectedThread.worktree || selectedThread.repo || "",
                        )
                        .catch(fail)
                    }
                  >
                    {selectedThread.worktree || selectedThread.repo || "—"}
                  </button>
                </div>
                {attentionFor(selectedThread.id).map((item) => (
                  <AttentionCard
                    key={item.attn_id + ":" + item.revision}
                    item={item}
                    thread={selectedThread}
                    readOnly={!connected || !permitted("operate")}
                    onRespond={respond}
                    onDismiss={dismissAttention}
                    rpc={rpc}
                    fail={fail}
                  />
                ))}
                {!selectedThread.is_orchestrator && (
                  <LoopsSection
                    key={selectedThread.id}
                    thread={selectedThread}
                    connected={connected}
                    focus={loopFocus === selectedThread.id}
                    onFocused={() => setLoopFocus(undefined)}
                  />
                )}
                {selectedThread.last_report && (
                  <section className="inspector-report">
                    <h3>Latest report</h3>
                    <Markdown text={selectedThread.last_report.summary || ""} />
                  </section>
                )}
                <details>
                  <summary>Full thread state</summary>
                  <DataView value={selectedThread} />
                </details>
              </div>
            </aside>
          )}
        </div>
        <nav className="compact-nav" aria-label="Sections">
          <button
            aria-current={section === "chat" ? "page" : undefined}
            onClick={() => {
              setSection("chat");
            }}
          >
            <MessageSquare size={15} />
            Chat
          </button>
          <button
            aria-current={section === "attention" ? "page" : undefined}
            onClick={() => setSection("attention")}
          >
            <Bell size={15} />
            Needs you
            {view.attention.length > 0 && (
              <>
                {" "}
                <span className="count">{view.attention.length}</span>
              </>
            )}
          </button>
          <button
            aria-current={section === "grid" ? "page" : undefined}
            onClick={() => setSection("grid")}
          >
            <LayoutGrid size={15} />
            Threads
          </button>
          <button
            aria-expanded={sidebar}
            aria-controls="twr-sidebar"
            onClick={() => setSidebar((v) => !v)}
          >
            <MoreHorizontal size={16} />
            More
          </button>
        </nav>

        {terminals.length > 0 && (
          <section
            className={`terminal-dock ${terminalVisible ? "" : "collapsed"}`}
            aria-label="Terminals"
          >
            <div className="terminal-tabs">
              <button
                className="icon-button"
                aria-label={
                  terminalVisible ? "Collapse terminals" : "Expand terminals"
                }
                title={
                  terminalVisible ? "Collapse terminals" : "Expand terminals"
                }
                aria-expanded={terminalVisible}
                aria-controls="twr-terminal-content"
                onClick={() => setTerminalVisible((v) => !v)}
              >
                <ChevronDown size={15} />
              </button>
              {terminals.map((t) => (
                <div
                  className={`terminal-tab ${t.id === activeTerminal ? "active" : ""}`}
                  key={t.id}
                >
                  <button
                    aria-current={t.id === activeTerminal ? "true" : undefined}
                    onClick={() => {
                      setActiveTerminal(t.id);
                      setTerminalVisible(true);
                    }}
                  >
                    {t.exited ? (
                      <Square size={10} />
                    ) : (
                      <TerminalSquare size={13} />
                    )}
                    <span>{t.title}</span>
                    {t.exited && (
                      <span className="visually-hidden"> (exited)</span>
                    )}
                  </button>
                  <button
                    aria-label={`Close ${t.title}`}
                    title={`Close ${t.title}`}
                    onClick={() =>
                      setConfirmation({
                        title: "Close terminal?",
                        detail: t.exited
                          ? "Remove this terminal tab?"
                          : "Its interactive program will exit. The hub and other agents keep running.",
                        action: t.exited ? "Remove tab" : "Close terminal",
                        destructive: !t.exited,
                        run: () => {
                          terminalSnapshots.current.changed();
                          void hostApi
                            .terminalClose(t.id)
                            .then(() => {
                              terminalSnapshots.current.removed(t.id);
                              setTerminals((old) =>
                                old.filter((s) => s.id !== t.id),
                              );
                              if (activeTerminal === t.id)
                                setActiveTerminal(
                                  terminals.find((s) => s.id !== t.id)?.id,
                                );
                            })
                            .catch(fail);
                        },
                      })
                    }
                  >
                    <X size={12} />
                  </button>
                </div>
              ))}
            </div>
            <div
              className="terminal-content"
              id="twr-terminal-content"
              style={{ display: terminalVisible ? "block" : "none" }}
            >
              <Suspense
                fallback={
                  <div className="transcript-loading">
                    <Spinner />
                    Opening terminal…
                  </div>
                }
              >
                {terminals.map((t) => (
                  <Terminal
                    key={t.id}
                    session={t}
                    visible={terminalVisible && activeTerminal === t.id}
                  />
                ))}
              </Suspense>
            </div>
          </section>
        )}
      </main>
      {error && (
        <div role="alert" className="toast" data-modal-keep="">
          <AlertCircle size={17} />
          <span>{error}</span>
          <button
            aria-label="Dismiss error"
            title="Dismiss"
            onClick={() => setError("")}
          >
            <X size={15} />
          </button>
        </div>
      )}
      {notice && !error && !noticeInInspector && (
        <div role="status" className="toast notice-toast" data-modal-keep="">
          <Check size={17} aria-hidden="true" />
          <span>{notice}</span>
          <button
            aria-label="Dismiss notice"
            title="Dismiss"
            onClick={() => setNotice("")}
          >
            <X size={15} />
          </button>
        </div>
      )}
      {loopEditor && (
        <LoopEditorDialog
          source={loopEditor}
          thread={
            loopEditor.kind === "card"
              ? view.threads.find((t) => t.id === loopEditor.thread)
              : undefined
          }
          onClose={() => setLoopEditor(undefined)}
        />
      )}
      {palette && (
        <Dialog
          title="Commands"
          subtitle="Search actions and settings"
          onClose={() => setPalette(false)}
        >
          <div className="palette-search">
            <Search size={18} />
            <input
              autoFocus
              aria-label="Search commands"
              aria-controls="twr-palette-list"
              aria-autocomplete="list"
              aria-activedescendant={
                matching[paletteIndex]
                  ? `twr-palette-${paletteIndex}`
                  : undefined
              }
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search actions…"
              onKeyDown={(e) => {
                if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                  e.preventDefault();
                  setPaletteIndex((i) =>
                    matching.length
                      ? (i +
                          (e.key === "ArrowDown" ? 1 : matching.length - 1)) %
                        matching.length
                      : 0,
                  );
                }
                if (e.key === "Enter" && matching[paletteIndex])
                  openOperation(matching[paletteIndex], {
                    thread: selected || destination || "",
                  });
              }}
            />
          </div>
          <div className="palette-list">
            <div
              className="palette-options"
              id="twr-palette-list"
              role="listbox"
              aria-label="Commands"
            >
              {matching.map((command, index) => (
                <button
                  data-cli={command.cli ? "true" : undefined}
                  data-palette-active={index === paletteIndex}
                  className={index === paletteIndex ? "active" : ""}
                  role="option"
                  id={`twr-palette-${index}`}
                  aria-selected={index === paletteIndex}
                  tabIndex={-1}
                  key={command.id}
                  onClick={() =>
                    openOperation(command, {
                      thread: selected || destination || "",
                    })
                  }
                >
                  <span>
                    <b>{command.title}</b>
                    <small>{command.description.slice(0, 130)}</small>
                  </span>
                  <span className="visually-hidden">, </span>
                  <span className="command-group">{command.group}</span>
                  <ChevronRight size={15} />
                </button>
              ))}
            </div>
            {!matching.length && (
              <p className="muted" role="status">
                No matching commands.
              </p>
            )}
            {permitted("terminal") && (
              <div className="palette-cli">
                <label>
                  <input
                    type="checkbox"
                    role="switch"
                    checked={paletteCli}
                    aria-describedby="twr-palette-cli-hint"
                    onChange={(event) => setPaletteCli(event.target.checked)}
                  />
                  Show CLI commands
                </label>
                <small id="twr-palette-cli-hint">
                  Each runs in a terminal here.
                </small>
                {(paletteCli || query.trim()) && !cliCommands.length && (
                  <button
                    type="button"
                    onClick={() =>
                      void hostApi.catalog().then(setCliCommands).catch(fail)
                    }
                  >
                    Reload CLI commands
                  </button>
                )}
              </div>
            )}
          </div>
        </Dialog>
      )}
      {operation &&
        (() => {
          const context = {
            command: operation,
            values,
            threads: view.threads,
            info,
            admin: permitted("admin"),
            modelCatalog,
            lists: pickerLists,
            orchestrator: Boolean(orchestrator),
          };
          const shown = operation.fields.filter(
            (field) =>
              // The setup card choice goes with the New thread form's loop only.
              !(
                operation.id === "new" &&
                field.key === "loop_setup" &&
                !values.implement
              ) &&
              // A form opened for a thread names it in its subtitle instead.
              !(field.key === "thread" && fixedThread),
          );
          const { essential, advanced } = splitFields(shown, values);
          const renderField = (field: (typeof shown)[number]) => (
            <Fragment key={field.key}>
              <FieldInput
                field={resolveField(field, context)}
                value={values[field.key]}
                onChange={(value) =>
                  setValues((old) => ({ ...old, [field.key]: value }))
                }
              />
              {operation.id === "new" &&
                field.key === "implement" &&
                values.implement && (
                  <NewThreadLoopLine
                    project={values.project}
                    connected={connected}
                  />
                )}
            </Fragment>
          );
          const cwd = (operation.cli || operation.method === "thread.new") && (
            <FieldInput
              field={{
                key: "_cwd",
                label:
                  operation.method === "thread.new"
                    ? "Resolve project paths from"
                    : "Working directory",
                type: "directory",
                required: true,
                description:
                  "Relative paths in this command are resolved from this folder.",
              }}
              value={values._cwd}
              onChange={(value) =>
                setValues((old) => ({ ...old, _cwd: value }))
              }
            />
          );
          // New thread's folder for relative paths goes under More options with the rest.
          const cwdAdvanced = operation.method === "thread.new";
          return (
            <Dialog
              title={operation.title}
              subtitle={
                fixedThread
                  ? `For ${fixedThread}.${operation.description ? " " + operation.description : ""}`
                  : operation.description
              }
              onClose={() => {
                if (!operationBusy) setOperation(undefined);
              }}
              wide={operation.fields.some((f) => f.type === "textarea")}
            >
              {operationError && (
                <div className="operation-error error-banner" role="alert">
                  {operationError}
                </div>
              )}
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  void execute();
                }}
              >
                <div className="operation-fields">
                  {fixedThread && (
                    // Still the form's value, for the QA suites and the hub.
                    <input
                      type="hidden"
                      id="field-thread"
                      value={values.thread ?? ""}
                    />
                  )}
                  {essential.map(renderField)}
                  {(advanced.length > 0 || (cwd && cwdAdvanced)) && (
                    <details
                      className="more-options"
                      open={moreOpen}
                      onToggle={(event) =>
                        setMoreOpen(event.currentTarget.open)
                      }
                    >
                      <summary>More options</summary>
                      <div className="more-options-fields">
                        {advanced.map(renderField)}
                        {cwdAdvanced && cwd}
                      </div>
                    </details>
                  )}
                  {!cwdAdvanced && cwd}
                  {operation.cli && (
                    <p className="form-note">
                      Runs in this workspace’s embedded terminal. Any
                      interactive confirmation or login stays there.
                    </p>
                  )}

                  {result !== undefined && (
                    <div className="operation-result">
                      {operation.id === "job-log" ? (
                        <JobLog job={values.job} rpc={rpc} />
                      ) : operation.id === "access" ? (
                        <AccessResult value={result} />
                      ) : operation.id === "context-read" ? (
                        <ContextEditor
                          key={values.project + ":" + result.hash}
                          value={result}
                          project={values.project}
                          rpc={rpc}
                          fail={fail}
                        />
                      ) : (
                        <CommandResult
                          method={operation.method}
                          value={result}
                          values={values}
                          onOpenThread={(id) => {
                            setOperation(undefined);
                            setDestination(id);
                            setSelected(undefined);
                            setSection("chat");
                          }}
                          onOpenLink={(url) =>
                            void hostApi.openExternal(url).catch(fail)
                          }
                          onUpdateSettings={() => {
                            setOperation(undefined);
                            setSection("settings");
                          }}
                          onError={fail}
                        />
                      )}
                    </div>
                  )}
                </div>
                <footer className="dialog-footer">
                  <span>In {workspace}</span>
                  <div>
                    <button
                      type="button"
                      onClick={() => setOperation(undefined)}
                      disabled={operationBusy}
                    >
                      {result !== undefined ? "Close" : "Cancel"}
                    </button>
                    {/* An orchestrator chosen is final for this form: no offer to
                        switch again (Close stays). */}
                    {!(
                      result !== undefined &&
                      operation.method === "orchestrator.use"
                    ) && (
                      <button
                        className="primary"
                        type="submit"
                        disabled={operationBusy}
                      >
                        {operationBusy ? (
                          <Spinner />
                        ) : operation.cli ? (
                          <TerminalSquare size={15} />
                        ) : operation.id === "new" ? (
                          <Plus size={15} />
                        ) : (
                          <ArrowUpRight size={15} />
                        )}{" "}
                        {operation.cli
                          ? "Open terminal"
                          : operationAction(operation, result !== undefined)}
                      </button>
                    )}
                  </div>
                </footer>
              </form>
            </Dialog>
          );
        })()}
      {confirmation && (
        <Dialog
          title={confirmation.title}
          subtitle={confirmation.detail}
          onClose={() => setConfirmation(undefined)}
        >
          <footer className="dialog-footer">
            <span />
            <div>
              <button onClick={() => setConfirmation(undefined)}>Cancel</button>
              {confirmation.alt && (
                <button
                  onClick={() => {
                    const run = confirmation.alt!.run;
                    setConfirmation(undefined);
                    run();
                  }}
                >
                  {confirmation.alt.action}
                </button>
              )}
              <button
                className={confirmation.destructive ? "danger" : "primary"}
                onClick={() => {
                  const run = confirmation.run;
                  setConfirmation(undefined);
                  run();
                }}
              >
                {confirmation.action}
              </button>
            </div>
          </footer>
        </Dialog>
      )}
      {searchOpen && (
        <ConversationSearch
          rpc={rpc}
          workspace={workspace}
          hubName={
            hostId === "local"
              ? "This computer"
              : String(
                  inboxSources.find((source) => source.hubId === hostId)
                    ?.hubName ||
                    info?.hostname ||
                    hostId,
                )
          }
          threads={view.threads}
          onClose={() => setSearchOpen(false)}
        />
      )}
      {workspaceModal && (
        <Dialog
          title="Workspaces"
          subtitle="Each workspace has its own hub, conversation, and threads."
          onClose={() => setWorkspaceModal(false)}
        >
          <div className="operation-fields">
            {workspaces.map((w) => (
              <div className="workspace-row" key={workspaceId(w)}>
                <button
                  aria-current={
                    workspaceId(w) === workspace ? "true" : undefined
                  }
                  onClick={() => {
                    setWorkspaceModal(false);
                    void connect(workspaceId(w), { byId: true });
                  }}
                >
                  {workspaceLabel(w)}
                  <span className="visually-hidden">, </span>
                  <span>{w.state || w.status}</span>
                </button>
                <button
                  className="icon-button danger-quiet"
                  aria-label={`Remove workspace ${workspaceLabel(w)}`}
                  title={`Remove workspace ${workspaceLabel(w)}`}
                  onClick={() => {
                    setWorkspaceModal(false);
                    cliAction("ws rm", { name: workspaceId(w) });
                  }}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            ))}
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void hostApi
                  .cli(["ws", "new", newWorkspace])
                  .then((r) => {
                    if (r.code) throw new Error(r.stderr || r.stdout);
                    setWorkspaceModal(false);
                    setNewWorkspace("");
                    return connect(newWorkspace);
                  })
                  .catch(fail);
              }}
            >
              <label className="field">
                New workspace name
                <input
                  value={newWorkspace}
                  onChange={(e) => setNewWorkspace(e.target.value)}
                  aria-describedby="twr-workspace-name-hint"
                  pattern="[a-z0-9][a-z0-9-]{0,31}"
                  maxLength={32}
                  required
                  placeholder="e.g. client-project"
                />
              </label>
              <span className="visually-hidden" id="twr-workspace-name-hint">
                Lowercase letters, numbers and hyphens, starting with a letter
                or number; up to 32 characters.
              </span>
              <button className="primary">
                <Plus size={15} />
                Create workspace
              </button>
            </form>
          </div>
        </Dialog>
      )}
      {document.documentElement.dataset.mobile === "true" && (
        <nav className="mobile-tabs" aria-label="Main navigation">
          <button
            aria-current={section === "chat" ? "page" : undefined}
            onClick={() => {
              setSection("chat");
              setSidebar(false);
            }}
          >
            <MessageSquare size={19} />
            <span>Chat</span>
          </button>
          <button
            aria-current={section === "attention" ? "page" : undefined}
            onClick={() => {
              setSection("attention");
              setSidebar(false);
            }}
          >
            <Bell size={19} />
            <span>
              Needs you
              {view.attention.length ? ` · ${view.attention.length}` : ""}
            </span>
          </button>
          <button
            aria-current={section === "grid" ? "page" : undefined}
            onClick={() => {
              setSection("grid");
              setSidebar(false);
            }}
          >
            <LayoutGrid size={19} />
            <span>Threads</span>
          </button>
          <button
            aria-expanded={sidebar}
            aria-controls="twr-sidebar"
            onClick={() => setSidebar((v) => !v)}
          >
            <MoreHorizontal size={19} />
            <span>More</span>
          </button>
        </nav>
      )}
      <LinkConfirm onError={fail} />
      <span id="twr-thread-open-hint" hidden>
        Details shown. Press Enter to open this conversation.
      </span>
    </div>
  );
  return (
    <LoopContext.Provider value={loopActions}>{shell}</LoopContext.Provider>
  );
}

/** Memoized, with stable `onSelect`/`onOpen` taking the thread's id and `items` shared
 * per thread: typing and streaming don't redraw every card. */
const ThreadCard = memo(function ThreadCard({
  thread,
  items,
  selected,
  dived = false,
  pinned,
  onSelect,
  onOpen,
  onLoop,
  offer = false,
  large = false,
  listItem = false,
}: {
  thread: Thread;
  items: Attention[];
  selected: boolean;
  dived?: boolean;
  pinned: boolean;
  onSelect: (id: string) => void;
  onOpen: (id: string) => void;
  /** The loop chip's click: the sidebar's cards show the chip, and so do the grid's in a
   * narrow window (a phone), where the grid is the thread list. */
  onLoop?: (id: string) => void;
  /** Offer a Review loop on the thread's finished turn with changes (where the chip shows). */
  offer?: boolean;
  large?: boolean;
  listItem?: boolean;
}) {
  const card = (
    <ThreadCardButton
      thread={thread}
      items={items}
      selected={selected}
      dived={dived}
      pinned={pinned}
      onSelect={() => onSelect(thread.id)}
      onOpen={() => onOpen(thread.id)}
      onLoop={onLoop && (() => onLoop(thread.id))}
      large={large}
    />
  );
  const item = offer ? (
    <>
      {card}
      <ReviewLoopOffer thread={thread} className="thread-card-offer" />
    </>
  ) : (
    card
  );
  return listItem ? (
    <div role="listitem" className={`thread-item ${offer ? "has-offer" : ""}`}>
      {item}
    </div>
  ) : (
    item
  );
});
function ThreadCardButton({
  thread,
  items,
  selected,
  dived,
  pinned,
  onSelect,
  onOpen,
  onLoop,
  large,
}: {
  thread: Thread;
  items: Attention[];
  selected: boolean;
  dived: boolean;
  pinned: boolean;
  onSelect: () => void;
  onOpen: () => void;
  onLoop?: () => void;
  large: boolean;
}) {
  const git = thread.git || thread.git_snapshot;
  const report = thread.last_report;
  const mobile = document.documentElement.dataset.mobile === "true";
  return (
    <button
      className={`thread-card ${selected ? "selected" : ""} ${dived ? "dived" : ""} ${large ? "large" : ""}`}
      aria-current={dived ? "location" : undefined}
      aria-describedby={mobile && selected ? "twr-thread-open-hint" : undefined}
      style={threadStyle(thread.accent)}
      onClick={(event) => {
        // A click on the loop chip opens the inspector at the loop's progress.
        if (
          onLoop &&
          event.target instanceof Element &&
          event.target.closest(".loop-chip")
        )
          onLoop();
        else onSelect();
      }}
      onDoubleClick={mobile ? onOpen : undefined}
      onKeyDown={(e) => {
        if (e.key === "Enter" && selected) {
          e.preventDefault();
          onOpen();
        }
      }}
    >
      <div className="thread-card-title">
        <span className="thread-color-dot" aria-hidden="true" />
        <b>{thread.name}</b>
        {dived && (
          <ArrowUpRight
            size={13}
            className="dive-marker thread-ink"
            role="img"
            aria-label="Current destination"
          />
        )}
        {pinned && <Pin size={11} role="img" aria-label="Pinned" />}
        <span className="visually-hidden">, </span>
        <span className={`thread-status status-${thread.status}`}>
          {statusIcon(thread.status)}
          <span className="thread-status-label">
            {thread.status_label || thread.status}
          </span>
        </span>
      </div>

      {onLoop && thread.loop_line && (
        <>
          <span className="visually-hidden">. </span>
          <LoopChip thread={thread} />
        </>
      )}
      {onLoop && !thread.loop_line && endedLately(thread) && (
        <>
          <span className="visually-hidden">. </span>
          <LoopEndedLine thread={thread} />
        </>
      )}
      <span className="visually-hidden">. </span>
      {items[0] ? (
        <span className="thread-card-request">
          <AlertCircle size={12} />
          <span className="visually-hidden">Request: </span>
          {requestLine(items[0])}
        </span>
      ) : report && ["done", "idle", "parked"].includes(thread.status) ? (
        <span className="thread-card-summary">{report.summary}</span>
      ) : (
        <span className="thread-card-summary">
          {auditingWords(thread) ||
            thread.activity ||
            (thread.background_tasks &&
              Object.values(thread.background_tasks)
                .map((t: any) => t.description)
                .join(" · ")) ||
            thread.project ||
            "Ready for a task"}
        </span>
      )}
      <span className="visually-hidden">. </span>
      <span className="thread-card-runtime">
        {thread.runtime}
        {thread.box_name !== "local" ? " @" + thread.box_name : ""} ·{" "}
        {thread.model_actual || thread.model || "default model"}
        {git && (
          <>
            {" "}
            · <GitBranch size={11} />
            {git.branch || "detached"}
            {git.dirty_files ? " *" : ""}
            {git.ahead ? ` +${git.ahead}` : ""}
            {git.behind ? ` −${git.behind}` : ""}
          </>
        )}
      </span>
    </button>
  );
}
function AttentionCard({
  item,
  readOnly = false,
  thread,
  onRespond,
  onDismiss,
  rpc,
  fail,
}: {
  item: Attention;
  readOnly?: boolean;
  thread?: Thread;
  /** Answers through App's live-view guard; rejects when it can't be answered now. */
  onRespond: (
    item: Attention,
    answer: string,
    message?: string,
  ) => Promise<void>;
  onDismiss: (item: Attention) => Promise<void>;
  rpc: (method: string, params?: Json) => Promise<Json>;
  fail: (e: unknown) => void;
}) {
  const [answer, setAnswer] = useState("");
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  // Once an answer is accepted the card stays answered until the next state removes it:
  // a second click would only meet the stale revision.
  const [sent, setSent] = useState(false);
  const [requestError, setRequestError] = useState("");
  const options = item.options || [];
  const ids = useId();
  const response = useRef<HTMLDivElement>(null);
  const arming = useArming(response, item.attn_id + ":" + item.revision);
  const pending = useRef(false);
  const answered = useRef(false);
  const settle = async (run: () => Promise<void>) => {
    // Clicks and keys that land before the options have been on screen for 600 ms were
    // meant for whatever was there before (a card that just slid away, the previous
    // revision): they answer nothing.
    if (
      pending.current ||
      answered.current ||
      !canRespond(item, busy) ||
      !mayAnswer({
        arming: arming.state(),
        now: performance.now(),
        busy,
        sent,
        readOnly,
      })
    )
      return;
    pending.current = true;
    setBusy(true);
    setRequestError("");
    try {
      await run();
      answered.current = true;
      setSent(true);
    } catch (e) {
      setRequestError(errorMessage(e));
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  const respond = (value: string) =>
    settle(() => onRespond(item, value, message || undefined));
  const locked = readOnly || busy || sent || !item.revision || item.incomplete;
  const waiting = !locked && !arming.armed;
  if (item.loop_setup)
    return (
      <LoopSetupCard
        item={item}
        thread={thread}
        readOnly={readOnly}
        onRespond={onRespond}
      />
    );
  return (
    <article
      className={`attention-card attention-${item.reason}`}
      tabIndex={0}
      aria-labelledby={`${ids}-kind ${ids}-thread`}
      aria-describedby={`${ids}-summary`}
      aria-keyshortcuts={
        options.length && !readOnly
          ? options.map((_, i) => String(i + 1)).join(" ")
          : undefined
      }
      onKeyDown={(event) => {
        if (
          event.target !== event.currentTarget ||
          locked ||
          event.ctrlKey ||
          event.metaKey ||
          event.altKey
        )
          return;
        const answer = approvalShortcut(item, busy, event);
        if (answer !== undefined) {
          event.preventDefault();
          void respond(answer);
        }
      }}
    >
      <header>
        <span className="attention-kind" id={`${ids}-kind`}>
          <AlertCircle size={14} />
          {attentionKindLabel(item)}
        </span>
        <span id={`${ids}-thread`}>{thread?.name || "twr"}</span>
      </header>
      <div className="attention-body">
        {item.incomplete && (
          <p className="error-text">
            The full request could not be loaded. Answering is disabled until it
            can be reviewed.
            <button
              type="button"
              onClick={() =>
                void rpc("desktop.retry_attention", {
                  attn_id: item.attn_id,
                }).catch(fail)
              }
            >
              Retry loading request
            </button>
          </p>
        )}
        {item.delete ? (
          <DeleteBriefView
            brief={item.delete}
            summary={item.summary}
            id={`${ids}-summary`}
          />
        ) : (
          <pre className="attention-summary" id={`${ids}-summary`}>
            {item.summary}
          </pre>
        )}
        {item.context?.task && (
          <details>
            <summary>Task</summary>
            <pre>{item.context.task}</pre>
          </details>
        )}
        {item.context?.why && <p>{item.context.why}</p>}
        {item.context?.cwd && (
          <code className="request-cwd">{item.context.cwd}</code>
        )}
        {item.context?.input && (
          <pre className="full-request">{item.context.input}</pre>
        )}
        {item.context?.said && (
          <details>
            <summary>What the agent said</summary>
            <Markdown text={item.context.said} />
          </details>
        )}
        {item.note && <p className="attention-note">{item.note}</p>}
      </div>
      {readOnly && <p className="muted">This device has read-only access.</p>}
      <div className="attention-response" ref={response}>
        <input
          aria-label="Optional message with your decision"
          aria-describedby={requestError ? `${ids}-error` : undefined}
          placeholder="Add a note (optional)…"
          value={message}
          onChange={(e) => setMessage(e.target.value)}
          disabled={readOnly || busy || sent}
        />
        <div
          className={`attention-options ${waiting ? "arming" : ""}`}
          data-armed={arming.armed && !locked ? "true" : "false"}
        >
          {options.map((option, i) => (
            <button
              disabled={locked}
              aria-disabled={waiting || undefined}
              key={option + ":" + i}
              aria-keyshortcuts={String(i + 1)}
              onClick={() => void respond(option)}
            >
              <kbd aria-hidden="true">{i + 1}</kbd>
              {option === "allow"
                ? "Allow"
                : option === "deny"
                  ? "Deny"
                  : item.loop_stuck
                    ? // A stuck loop's `resume` and `stop`, worded as the loop's
                      // own Resume and Stop.
                      option.charAt(0).toUpperCase() + option.slice(1)
                    : option}
            </button>
          ))}
          {!options.length &&
            ["question", "permission"].includes(item.reason) && (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  if (answer.trim()) void respond(answer);
                }}
              >
                <input
                  aria-label="Your answer"
                  aria-required="true"
                  aria-describedby={requestError ? `${ids}-error` : undefined}
                  aria-invalid={requestError ? true : undefined}
                  value={answer}
                  onChange={(e) => setAnswer(e.target.value)}
                  placeholder="Your answer…"
                  disabled={readOnly || busy || sent}
                />
                <button
                  disabled={locked || !answer.trim()}
                  aria-disabled={waiting || undefined}
                >
                  Answer
                </button>
              </form>
            )}
          {!["permission", "question"].includes(item.reason) &&
            !item.loop_stuck && (
              <button
                disabled={locked}
                aria-disabled={waiting || undefined}
                onClick={() => void settle(() => onDismiss(item))}
              >
                Dismiss
              </button>
            )}
          {busy && <Spinner />}
          {sent && (
            <span className="attention-sent" role="status">
              <Check size={14} aria-hidden="true" />
              Sent
            </span>
          )}
        </div>
        {requestError && (
          <p role="alert" className="error-text" id={`${ids}-error`}>
            {requestError} Review the current request before trying again.
          </p>
        )}
      </div>
    </article>
  );
}
/** Memoized: typing in the composer doesn't redraw the transcript. */
const Conversation = memo(function Conversation({
  events,
  showTools,
  showThinking,
  loading,
  error,
  earlier,
  earlierBusy,
  target,
  threads,
  onSetup,
  connected,
  summaries,
  onVisibleRoutines,
  onError,
  offer,
  sentImage,
  working = false,
  animate = true,
}: {
  /** The thread shown runs a turn ([`conversationWorks`]): the working cursor waits where
   * its next text will appear. */
  working?: boolean;
  /** `[tui] animate`: `false` keeps the cursor a still `_`. */
  animate?: boolean;
  /** The thread whose finished turn with changes the conversation offers a review loop. */
  offer?: Thread;
  /** The preview this client still holds of a file a message named, by its path. */
  sentImage?: (path: string) => string | undefined;
  onVisibleRoutines: (threads: string[]) => void;
  onError: (error: unknown) => void;
  summaries: Summary[];
  events: HubEvent[];
  showTools: boolean;
  showThinking: boolean;
  loading: boolean;
  error: string;
  earlier?: () => void;
  earlierBusy: boolean;
  target?: Thread;
  threads: Thread[];
  onSetup: () => void;
  connected: boolean;
}) {
  const hostApi = useHostAPI();
  const parent = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [scrollMargin, setScrollMargin] = useState(0);
  const [jumpTarget, setJumpTarget] = useState<string>();
  // A jump can be clamped at the bottom of a short history. Remember the
  // clicked message so another activation still steps back in that case.
  const [steppedFrom, setSteppedFrom] = useState<string>();
  const [, readScrollPosition] = useState(0);
  const hasScrolled = useRef(false);
  const follow = useRef(true);
  const [following, setFollowing] = useState(true);
  // Expanded messages and open tool details, by block: rows scrolled out of the virtual
  // list unmount, and come back as they were left.
  const [opened, setOpened] = useState<ReadonlyMap<string, boolean>>(
    () => new Map(),
  );
  const setOpen = useCallback((key: string, open: boolean) => {
    setOpened((old) => {
      if ((old.get(key) ?? false) === open) return old;
      const next = new Map(old);
      if (open) next.set(key, true);
      else next.delete(key);
      return next;
    });
  }, []);
  const blocks = useMemo(
    () =>
      foldRoutineBlocks(blocksOf(events), events, summaries).filter(
        (b) =>
          (showTools || b.kind !== "tool") &&
          (showThinking || b.kind !== "thinking"),
      ),
    [events, showTools, showThinking, summaries],
  );
  const virtual = useVirtualizer({
    count: blocks.length,
    getScrollElement: () => parent.current,
    estimateSize: () => 120,
    overscan: 8,
    getItemKey: (index) => blocks[index].id,
    scrollMargin,
    // Preserve the current message and pixel offset on every prepend, including
    // background loads and scrolling during a request. Bottom-follow stays ours.
    anchorTo: "end",
    followOnAppend: false,
  });
  // Controls and loading/error notices precede the virtual rows in the scroller.
  // Include their height when locating a message, including after a resize.
  useLayoutEffect(() => {
    const measure = () => {
      const margin = list.current?.offsetTop ?? 0;
      const delta = margin - virtual.options.scrollMargin;
      // The last prepend removes Load earlier. Keep the reading position when
      // that control (or a notice above the rows) changes the list's offset too.
      // Relative scrolling includes prepend adjustments held during iOS gestures;
      // DOM scrollTop can lag behind the virtualizer's layout position.
      if (delta && !follow.current && parent.current)
        virtual.scrollBy(delta, { behavior: "auto" });
      setScrollMargin(margin);
    };
    measure();
    const observer = new ResizeObserver(measure);
    if (parent.current) observer.observe(parent.current);
    return () => observer.disconnect();
  }, [loading, error, earlier, earlierBusy, virtual]);
  useLayoutEffect(() => {
    if (!jumpTarget) return;
    const index = blocks.findIndex((block) => block.id === jumpTarget);
    if (index < 0) {
      virtual.cancelScroll();
      setJumpTarget(undefined);
      return;
    }
    const message = parent.current?.querySelector<HTMLElement>(
      `[data-index="${index}"]`,
    );
    const destination = virtual.getOffsetForIndex(index, "start")?.[0];
    if (
      !message ||
      destination == null ||
      Math.abs((virtual.scrollOffset ?? 0) - destination) > 1
    ) {
      // Resolve the ID again on every pending layout: an in-flight history
      // prepend can move it while the virtualizer still retains a numeric index.
      virtual.scrollToIndex(index, { align: "start", behavior: "auto" });
      return;
    }
    // Alignment can precede the virtualizer's final reconciliation frames.
    // Retire that numeric command before a fast predecessor lookup prepends
    // rows under it. Subsequent measurements use normal prepend anchoring.
    virtual.cancelScroll();
    message.focus({ preventScroll: true });
    setJumpTarget(undefined);
  });
  const userIndexes = useMemo(
    () =>
      blocks.flatMap((block, index) => (block.kind === "user" ? [index] : [])),
    [blocks],
  );
  // Work in the virtualizer's layout coordinates. DOM scrollTop and rendered
  // row starts omit held iOS prepend corrections and cannot be mixed with them.
  const offset = virtual.scrollOffset ?? 0;
  const readingRow = virtual.getVirtualItemForOffset(offset - 1);
  const atBottom =
    (!hasScrolled.current && follow.current) ||
    !virtual.scrollRect?.height ||
    virtual.isAtEnd(1);
  // At the bottom offer the latest user message. Otherwise its start must be
  // above the viewport's top edge (1 CSS px tolerance); reaching that start
  // while scrolling upward advances to the preceding user message.
  let beforeIndex = atBottom
    ? blocks.length
    : readingRow && readingRow.start <= offset - 1
      ? readingRow.index + 1
      : 0;
  const steppedIndex = steppedFrom
    ? blocks.findIndex((block) => block.id === steppedFrom)
    : -1;
  const stepOffset =
    steppedIndex < 0
      ? undefined
      : virtual.getOffsetForIndex(steppedIndex, "start")?.[0];
  const atStep = stepOffset != null && Math.abs(offset - stepOffset) <= 1;
  if (steppedIndex >= 0 && (jumpTarget || atStep))
    beforeIndex = Math.min(beforeIndex, steppedIndex);
  const previousIndex = userIndexes.findLast((index) => index < beforeIndex);
  const previousUser =
    previousIndex == null ? undefined : blocks[previousIndex];
  // A message of files only reads as their names (never their paths).
  const previousUserLine = previousUser
    ? ((sent) =>
        sent.body.split(/\r\n|\r|\n/, 1)[0].trim() ||
        (sent.files.length
          ? "Attached " + sent.files.map((file) => file.name).join(", ")
          : "Blank first line"))(splitAttachments(previousUser.text))
    : "";
  const boundaryText =
    loading || (earlier && !error && connected)
      ? "Loading your previous message…"
      : error
        ? "Previous message unavailable"
        : earlier
          ? "Connect to load earlier messages"
          : userIndexes.length
            ? "No earlier messages from you"
            : "No messages from you yet";
  useEffect(() => {
    // Lookup must not turn off bottom-follow, move focus, or scroll. The parent
    // serializes/pages requests and fences their results on thread switches.
    if (
      !previousUser &&
      !jumpTarget &&
      earlier &&
      !earlierBusy &&
      !loading &&
      !error &&
      connected
    ) {
      const frame = requestAnimationFrame(() => earlier());
      return () => cancelAnimationFrame(frame);
    }
  }, [
    previousUser,
    jumpTarget,
    earlier,
    earlierBusy,
    loading,
    error,
    connected,
  ]);
  useEffect(() => {
    if (steppedFrom && !jumpTarget && !atStep) setSteppedFrom(undefined);
  }, [steppedFrom, jumpTarget, atStep]);
  function cancelMessageJump() {
    setSteppedFrom(undefined);
    setJumpTarget(undefined);
    virtual.cancelScroll();
  }
  const totalSize = virtual.getTotalSize();
  useLayoutEffect(() => {
    const element = parent.current;
    if (!element) return;
    const observer = new ResizeObserver(() => {
      if (follow.current) element.scrollTop = element.scrollHeight;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const visibleRoutineKey = [
    ...new Set(
      virtual
        .getVirtualItems()
        .map((row) => blocks[row.index])
        .filter((block) => block.children && block.about)
        .map((block) => block.about!),
    ),
  ]
    .sort()
    .join(",");
  useEffect(() => {
    onVisibleRoutines(visibleRoutineKey ? visibleRoutineKey.split(",") : []);
  }, [visibleRoutineKey, onVisibleRoutines]);
  const last = blocks.at(-1);
  // The working cursor shows only while the conversation is at its bottom (followed), and
  // never takes room: inline it is drawn over the text's end, on its own line in the gap
  // below the last message. So it neither moves the view nor shows where you read.
  const cursor =
    working && following && !loading && last ? cursorPlace(last) : undefined;
  function loadEarlier() {
    if (!earlier || earlierBusy || !parent.current) return;
    follow.current = false;
    setFollowing(false);
    earlier();
  }
  useEffect(() => {
    if (!follow.current || !blocks.length) return;
    const frame = requestAnimationFrame(() => {
      if (follow.current && parent.current)
        parent.current.scrollTop = parent.current.scrollHeight;
    });
    return () => cancelAnimationFrame(frame);
  }, [blocks.length, last?.text, totalSize]);
  const history = (
    <div
      className="conversation-scroll"
      ref={parent}
      role="region"
      aria-label={`Conversation with ${target?.name || "orchestrator"}`}
      aria-busy={loading || undefined}
      data-still={animate ? undefined : ""}
      tabIndex={0}
      onWheel={cancelMessageJump}
      onTouchStart={cancelMessageJump}
      onPointerDown={cancelMessageJump}
      onKeyDown={(event) => {
        if (
          [
            "ArrowUp",
            "ArrowDown",
            "PageUp",
            "PageDown",
            "Home",
            "End",
            " ",
          ].includes(event.key)
        )
          cancelMessageJump();
      }}
      onScroll={() => {
        const p = parent.current!;
        hasScrolled.current = true;
        // A clamped jump near the bottom is still a deliberate history jump.
        // Resume follow only when navigation leaves that jump position.
        follow.current =
          !jumpTarget &&
          !steppedFrom &&
          p.scrollHeight - p.scrollTop - p.clientHeight < 100;
        setFollowing(follow.current);
        // A boundary can be crossed within the same virtual range (even within
        // one tall message), where the virtualizer need not rerender itself.
        readScrollPosition((position) => position + 1);
        if (p.scrollTop < 40 && !loading && !earlierBusy && earlier)
          loadEarlier();
      }}
    >
      {earlier && (
        <button
          className="load-earlier"
          onClick={loadEarlier}
          disabled={earlierBusy}
        >
          {earlierBusy ? <Spinner /> : null}Load earlier turn
        </button>
      )}
      {error && (
        <div className="error-banner" role="status">
          {error}
        </div>
      )}
      {loading && (
        <div className="transcript-loading">
          <Spinner />
          Loading conversation…
        </div>
      )}
      {!loading && !blocks.length && (
        <Empty
          title={
            target
              ? target.is_orchestrator
                ? "What are we building?"
                : target.name
              : "One conversation. All your agents."
          }
          description={
            target
              ? target.is_orchestrator
                ? "Describe the outcome you want. Your orchestrator can coordinate the work, and bring decisions back to you."
                : "Send a task to this thread. Replies and requests will appear here."
              : "Choose the agent that will coordinate your workspace. Your existing subscriptions do the work."
          }
        >
          {!target && (
            <button className="primary" disabled={!connected} onClick={onSetup}>
              Choose your orchestrator
              <ArrowUpRight size={16} />
            </button>
          )}
          <div className="welcome-points">
            <span>
              <MessageSquare size={15} />
              Talk naturally
            </span>
            <span>
              <GitBranch size={15} />
              Work in parallel
            </span>
            <span>
              <Bell size={15} />
              Decide when needed
            </span>
          </div>
        </Empty>
      )}
      <div
        ref={list}
        className="transcript-virtual"
        style={{ height: totalSize, position: "relative" }}
      >
        {virtual.getVirtualItems().map((row) => {
          const block = blocks[row.index];
          return (
            <article
              key={block.id}
              data-index={row.index}
              ref={virtual.measureElement}
              className={`transcript-block block-${block.kind}`}
              tabIndex={block.kind === "user" ? -1 : undefined}
              aria-label={block.kind === "user" ? "Your message" : undefined}
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                width: "100%",
                transform: `translateY(${row.start - scrollMargin}px)`,
              }}
            >
              <div className="message-meta">
                <span className="message-avatar" aria-hidden="true">
                  {block.kind === "user" ? (
                    <span aria-hidden="true">›</span>
                  ) : block.kind === "tool" ? (
                    <Wrench size={15} />
                  ) : block.kind === "thinking" ? (
                    <Circle size={14} />
                  ) : (
                    <Asterisk size={16} />
                  )}
                </span>
                <b>
                  {block.kind === "user"
                    ? "You"
                    : block.kind === "tool"
                      ? block.text
                      : block.kind === "thinking"
                        ? "Reasoning"
                        : block.kind === "notice"
                          ? "twr"
                          : target?.name || "Agent"}
                </b>
                <time
                  dateTime={block.ts}
                  title={new Date(block.ts).toLocaleString()}
                >
                  {messageTime(block.ts)}
                </time>
                {block.pending && <Spinner />}
                {block.kind === "assistant" && !block.pending && target && (
                  <button
                    className="icon-button"
                    aria-label="Read message aloud"
                    title="Read this message aloud"
                    onClick={() =>
                      void hostApi
                        .rpc("speech.request", {
                          thread: target.id,
                          seq: block.seq,
                        })
                        .catch(onError)
                    }
                  >
                    <Volume2 size={13} />
                  </button>
                )}
                <CopyButton
                  className="icon-button copy-message"
                  label="Copy message"
                  size={13}
                  text={() => block.detail || block.text}
                  onError={onError}
                />
              </div>
              {block.children ? (
                <ThreadBox thread={aboutThread(threads, block.about)}>
                  <details
                    className="routine-updates"
                    open={opened.get("details:" + block.id) ?? false}
                    onToggle={(event) =>
                      setOpen("details:" + block.id, event.currentTarget.open)
                    }
                  >
                    <summary>
                      {block.text}
                      <span>
                        {" "}
                        · {block.children.length} update
                        {block.children.length === 1 ? "" : "s"}
                      </span>
                    </summary>
                    {block.children.map((entry) => (
                      <div key={entry.id}>
                        <time dateTime={entry.ts}>{messageTime(entry.ts)}</time>
                        <Markdown text={entry.text} />
                      </div>
                    ))}
                  </details>
                </ThreadBox>
              ) : block.kind === "tool" ? (
                <details
                  open={opened.get("details:" + block.id) ?? false}
                  onToggle={(event) =>
                    setOpen("details:" + block.id, event.currentTarget.open)
                  }
                >
                  <summary>
                    {block.detail?.split("\n")[0] || "Tool call"}
                  </summary>
                  <MessageBody
                    text={block.detail || ""}
                    mono
                    expanded={opened.get(block.id) ?? false}
                    onExpandedChange={(open) => setOpen(block.id, open)}
                  />
                </details>
              ) : block.kind === "user" || block.kind === "notice" ? (
                // A prompt the orchestrator forwarded is a notice: the files it names show as
                // chips too, never their paths.
                // A hub update about a worker sits in that worker's box.
                <ThreadBox
                  thread={
                    block.kind === "notice"
                      ? aboutThread(threads, block.about)
                      : undefined
                  }
                >
                  <SentMessage
                    text={block.text}
                    sentImage={sentImage}
                    expanded={opened.get(block.id) ?? false}
                    onExpandedChange={(open) => setOpen(block.id, open)}
                  />
                </ThreadBox>
              ) : (
                <MessageBody
                  text={block.text}
                  streaming={block.kind === "assistant" && !!block.pending}
                  working={cursor === "inline" && block === last}
                  threadTags={
                    block.kind === "assistant" && !!target?.is_orchestrator
                  }
                  threads={threads}
                  turnStartedAt={block.turnStartedAt}
                  expanded={opened.get(block.id) ?? false}
                  onExpandedChange={(open) => setOpen(block.id, open)}
                />
              )}
            </article>
          );
        })}
      </div>
      {cursor === "line" && (
        <div className="working-line" aria-hidden="true">
          <span className="working-cursor" />
        </div>
      )}
      {offer && !loading && (
        <div className="loop-offer-row">
          <span>
            {offer.name}'s last turn left changes no loop has reviewed.
          </span>
          <ReviewLoopOffer thread={offer} />
        </div>
      )}
      {!following && (
        <button
          className="jump-latest"
          onClick={() => {
            cancelMessageJump();
            follow.current = true;
            setFollowing(true);
            parent.current?.scrollTo({
              top: parent.current.scrollHeight,
              behavior: scrollBehavior(),
            });
          }}
        >
          <ArrowDown size={14} />
          Jump to latest
        </button>
      )}
    </div>
  );
  return (
    <>
      <div className="latest-user-message">
        {previousUser || userIndexes.length ? (
          <button
            type="button"
            title={previousUser ? previousUserLine : boundaryText}
            aria-label={
              previousUser
                ? `Jump to your previous message: ${previousUserLine}`
                : boundaryText
            }
            // Keep keyboard focus stable while a predecessor loads or at the
            // earliest boundary. An unavailable action remains a no-op.
            aria-disabled={!previousUser || undefined}
            onClick={() => {
              if (!previousUser || previousIndex == null) return;
              follow.current = false;
              setFollowing(false);
              setJumpTarget(previousUser.id);
              setSteppedFrom(previousUser.id);
            }}
          >
            <ArrowUpRight size={14} aria-hidden="true" />
            <span className="latest-user-label">You</span>
            <span className="latest-user-preview">
              {previousUser ? previousUserLine : boundaryText}
            </span>
          </button>
        ) : (
          <span className="latest-user-empty" role="status">
            {boundaryText}
          </span>
        )}
      </div>
      {history}
    </>
  );
});
function ContextEditor({
  value,
  project,
  rpc,
  fail,
}: {
  value: Json;
  project: string;
  rpc: (method: string, params?: Json) => Promise<Json>;
  fail: (e: unknown) => void;
}) {
  const editors = useEditorSessions();
  const key = "context:" + project;
  const existing = editors.get(key);
  const [text, setText] = useState(existing?.text ?? value.content ?? "");
  const [hash, setHash] = useState(existing?.hash ?? value.hash);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  return (
    <div className="editor-form">
      <label className="field">
        Standing context
        <textarea
          aria-label="Standing context"
          rows={14}
          disabled={value.truncated || value.utf8 === false}
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setSaved(false);
            editors.set(key, { text: e.target.value, hash });
          }}
        />
      </label>
      <button
        type="button"
        className="primary"
        disabled={busy || value.truncated || value.utf8 === false}
        onClick={() => {
          setBusy(true);
          void rpc("context.set", { project, content: text, expect_hash: hash })
            .then(() => rpc("context.read", { project }))
            .then((v) => {
              editors.clear(key);
              setHash(v.hash);
              setSaved(true);
            })
            .catch(fail)
            .finally(() => setBusy(false));
        }}
      >
        {busy ? <Spinner /> : null}Save context
      </button>
      {(value.truncated || value.utf8 === false) && (
        <p className="error-text">
          This file was truncated or is not UTF-8. Open it in your editor; the
          desktop will not overwrite a partial copy.
        </p>
      )}
      {saved && <p className="success-text">Context saved.</p>}
    </div>
  );
}

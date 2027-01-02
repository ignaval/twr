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
import { UploadController, unfinished } from "./uploads";
import { attachmentWait } from "./ComposerAttachments";
import {
  splitAttachments,
  withAttachments,
  type NamedFile,
} from "./attachmentText";
import { UsagePanel } from "./UsageLimits";
import {
  Composer,
  Drafts,
  composerMemory,
  useHasDraft,
  type ComposerVoiceSlots,
} from "./Composer";
import { ModelPicker, openModelPicker } from "./ModelPicker";
import { onSaveNow } from "./save-now";
import {
  changeProblem,
  droppedBySwitch,
  droppedWords,
  withoutDroppedText,
} from "./modelPick";
import { ConversationSearch } from "./InboxSearch";
import { stepTextSize, useLayoutPreferences } from "./layoutPreferences";
import {
  WORKSPACE_REFRESH_MS,
  labelOf,
  resolveWorkspace,
  workspaceEntries,
} from "./workspaceTree";
import { attentionSummary } from "./attentionSummary";
import { connectionWords, errorMessage } from "./errors";
import { savedAppearance } from "./appearance";
import { useHostAPI } from "./host";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
  useSyncExternalStore,
  type CSSProperties,
  type FormEvent,
  type ReactNode,
} from "react";
import {
  AlertCircle,
  Bell,
  CirclePause,
  Cpu,
  Download,
  Eye,
  Gauge,
  GitMerge,
  LayoutGrid,
  Pencil,
  Plus,
  Scissors,
  Search,
  Shrink,
  TerminalSquare,
  Trash2,
  WifiOff,
  Wrench,
  X,
} from "lucide-react";
import { landableOn, landOf, refusedLandings, type LandRefusal } from "./land";
import { LandRefusedDialog } from "./LandBrief";
import { openRequestsOf, useRequests, type OpenRequest } from "./requests";
import { RequestStrip } from "./RequestStrip";
import {
  commands as applicationCommands,
  firstOrchestratorCommand,
  parameters,
  commandArguments,
  confirmationOf,
  type Command,
} from "./commands";
import { accessLevel } from "./orchestrator-access";
import { engineNotice } from "./engineHubs";
import type {
  Attention,
  Briefing,
  BriefingKind,
  InboxSource,
  EngineHub,
  HubEvent,
  Json,
  OperationOptions,
  TerminalSession,
  Thread,
} from "./types";
import { DataView, LinkConfirm, Spinner } from "./ui";
import { findThread, pickerSources, splitFields } from "./fieldChoices";
import { AssistanceNotice, useAssistance } from "./assistance";
import { announcements, voiceHint } from "./voice";
import { blocksOf, mergeEvents, readingWords } from "./transcript";
import {
  ReadingContext,
  ReadingStore,
  readingTarget,
} from "./readingHighlight";
import { Manager, type Section } from "./Managers";
import type { MenuItem } from "./ActionsMenu";
// Drawn in AppHeader and Inspector now, and imported here still: their stylesheets
// (actions-menu.css, inspector.css) keep their places in the bundle, before palette.css.
import "./ActionsMenu";
import { StatusStrip, type StripItem } from "./StatusStrip";
import { hubOffline, offlineNoticeText, offlineThreads } from "./connectivity";
import "./ThreadActions";
import "./palette.css";
import { localWorkingDirectory } from "./paths";
import {
  LoopContext,
  LoopEditorDialog,
  isPhone,
  type LoopActions,
} from "./LoopViews";
import {
  countedRounds,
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
  reviewRequest,
  type EditorSource,
  type ImplementRequest,
  type LoopControlAction,
  type LoopState,
  type ReviewRequest,
} from "./loops";
import { announce, scrollBehavior } from "./a11y";
import {
  type AwaitedTurn,
  AWAIT_LIMIT_MS,
  animateChange,
  animateSetting,
  conversationWorks,
  lastTurnEnd,
  stillAwaited,
} from "./working";
import { omarchyInkVar, parseHex, threadInk } from "./threadColor";
import {
  applyOmarchyTheme,
  initial,
  nav,
  noAttention,
  storedList,
  type Confirmation,
  type Setter,
} from "./appHelpers";
import { Sidebar } from "./Sidebar";
import { AppHeader } from "./AppHeader";
import { NeedsYouView } from "./AttentionViews";
import { AwayRecap } from "./AwayRecap";
import { AttentionDock } from "./AttentionDock";
import { CrewStrip } from "./CrewStrip";
import { Conversation, QueuedMessages, ShellRuns } from "./Conversation";
import { ThreadGrid } from "./ThreadGrid";
import { Inspector, type DrawerTab } from "./Inspector";
import { WorkerBoxContext, type WorkerBoxes } from "./WorkerBox";
import { SheetAttention } from "./HandsFreeSheet";
import { readPhoneInput, savePhoneInput, type PhoneInput } from "./PhoneVoice";
import { TerminalDock } from "./TerminalDock";
import { VoiceDock, voiceAvailable } from "./VoiceDock";
import { BriefingContext, type BriefingEnv } from "./BriefingBlock";
import {
  askBriefing,
  briefingsOf,
  briefingSpeech,
  conversationEnded,
  updateBriefing,
  withBriefing,
  withoutConversation,
  type BriefingConversation,
  type LocalBriefing,
} from "./briefing";
import { localSpeech, playChime } from "./localSpeech";
import { OwnVoice } from "./ownVoice";
import {
  SpokenApprovals,
  onSpokenApprovals,
  readSpokenApprovals,
  saveSpokenApprovals,
} from "./spokenApprovals";
import { VoiceConfirmCard } from "./VoiceConfirmCard";
import { SpeakingIndicator } from "./SpeakingIndicator";
import {
  quietSpeaker,
  speakerPlaying,
  useLocalSpeaker,
} from "./useLocalSpeaker";
import {
  useStableList,
  useStableThread,
  useStableThreads,
} from "./stableThreads";
import {
  CommandPalette,
  ConfirmationDialog,
  Toasts,
  WorkspacesDialog,
} from "./AppDialogs";
import { OperationDialog, operationAction } from "./OperationDialog";
import { useAppShortcuts } from "./useAppShortcuts";
import { useAnnouncements } from "./useAnnouncements";
import { useMediaQuery, usePhone, useSidebar } from "./useSidebar";
import { flushSync } from "react-dom";

/** How long a briefing asked before the hub was connected waits for it. */
const BRIEFING_WAIT_MS = 20_000;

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
  // This device's speaker, followed on every page: the voice dock starts from it, and the
  // header offers Quiet while it reads on a page without the dock.
  const localSpeaker = useLocalSpeaker(hostApi);
  // A reply's Stop (Conversation.tsx): this device's speaker quiets, as the header's Quiet.
  const localSpeakerRef = useRef(localSpeaker);
  localSpeakerRef.current = localSpeaker;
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
  const {
    sidebar,
    setSidebar,
    narrow,
    sidebarRef,
    sidebarModal,
    sidebarShown,
  } = useSidebar();
  // At 1100 px and less the inspector lies over the conversation, not beside it.
  const inspectorOverlays = useMediaQuery("(max-width:1100px)");
  const narrowDrawer = useMediaQuery("(max-width: 640px)");
  /** A phone (the mobile app under 800 points): one screen, the conversation, with the
   * Talk button in the thumb zone (docs/mobile.md). Wider it is laid out as on the desktop. */
  const phone = usePhone();
  /** A worker's drawer is a modal sheet from the bottom on a phone (the peek) and in a
   * window 640 px wide or less; beside or over the conversation otherwise. */
  const drawerSheet = phone || narrowDrawer;
  /** The phone's input: the Talk button, or (⌨ Type) the message box; this device's choice. */
  const [phoneInput, setPhoneInputState] = useState<PhoneInput>(readPhoneInput);
  /** Where the voice dock goes in the message box (Composer's places), once it is mounted. */
  const [voiceSlots, setVoiceSlots] = useState<ComposerVoiceSlots>();
  /** Hands-free's sheet covers a phone's screen. */
  const [handsFreeSheet, setHandsFreeSheet] = useState(false);
  /** The attention dock expanded: Needs you, every workspace's requests as cards (the
   * dock's own control, a phone's Needs you badge, the tray and notifications). */
  const [needsYou, setNeedsYou] = useState(false);
  const openNeedsYou = () => {
    setSection("chat");
    setNeedsYou(true);
  };
  /** Catch me up: a briefing of the workspace read aloud (the voice dock's button, the
   * tray's Catch Me Up, a phone notification's Brief me, the palette). Set once the
   * briefings below are. */
  const catchUpRef = useRef<(workspace?: string) => void>(undefined);
  // Needs you is no page of its own any more: what still asks for it (a form's result, a
  // link in Needs you itself) opens the dock's expanded view.
  useLayoutEffect(() => {
    if (section === "attention") openNeedsYou();
  }, [section]);
  const layout = useLayoutPreferences();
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
  const [opened, setOpened] = useState<string>();
  /** Opens a conversation: a worker's, the orchestrator's (undefined), or again the one
   * already open. Each folds Needs you back into the dock: that conversation is what was
   * asked for. (What only keeps the destination valid uses `setOpened`.) */
  const setDestination = useCallback<Setter<string | undefined>>((value) => {
    setNeedsYou(false);
    setOpened(value);
  }, []);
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
  const [confirmation, setConfirmation] = useState<Confirmation>();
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
  const stopReading = useCallback(
    () =>
      void quietSpeaker(hostApi, rpc, localSpeakerRef.current.info).catch(fail),
    [hostApi, rpc, fail],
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
      setOpened(undefined);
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
  // The conversation's attached files (the message box lists them): a phone keeps the box
  // on screen while there are any, a draft or not.
  const hasFiles = useSyncExternalStore(uploads.subscribe, () =>
    uploads
      .getSnapshot()
      .some(
        (item) =>
          item.conversation === (destination || "orchestrator") &&
          item.workspace === workspace,
      ),
  );
  /** Focus is in the message box (or its controls): a phone keeps it on screen meanwhile. */
  const [composerFocused, setComposerFocused] = useState(false);
  useEffect(() => {
    const inBox = (node: EventTarget | null) =>
      node instanceof Element && !!node.closest(".composer");
    const focusIn = (event: FocusEvent) =>
      setComposerFocused(inBox(event.target));
    // Leaving for another of its controls, it still has it.
    const focusOut = (event: FocusEvent) =>
      setComposerFocused(inBox(event.relatedTarget));
    document.addEventListener("focusin", focusIn);
    document.addEventListener("focusout", focusOut);
    return () => {
      document.removeEventListener("focusin", focusIn);
      document.removeEventListener("focusout", focusOut);
    };
  }, []);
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
  // The live view comes whole with each change: what the conversation draws with keeps its
  // identity while it says the same (stableThreads.ts), so a worker's status tick redraws
  // its box, not the conversation.
  const wentOn = useStableList(view.went_on);
  const conversationThreads = useStableThreads(view.threads);
  const conversationTarget = useStableThread(target);
  // The requests that wait on you now: the feed keeps an update about one at its size.
  const openIds = useStableList(view.attention.map((item) => item.attn_id));
  const openRequests = useMemo(() => new Set(openIds), [openIds]);
  // What the user asked for and is still open (requests.ts): the strip above the
  // orchestrator's conversation. Undefined for a hub without requests.
  const { requests: hubRequests, refresh: refreshRequests } = useRequests({
    scope: `${hostId}:${workspace}`,
    connected,
    rpc,
    onEvent: hostApi.onEvent,
    view: view.requests,
  });
  const stripRequests = useMemo(
    () => openRequestsOf(hubRequests, view.threads),
    [hubRequests, view.threads],
  );
  const presentedEvents = useMemo(() => {
    const resolved = new Set(wentOn || []);
    return events.map((event) =>
      event.stall && resolved.has(event.stall)
        ? { ...event, routine: true }
        : event,
    );
  }, [events, wentOn]);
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
      let command = commands.find((c) => c.id === id);
      // Choosing the first orchestrator starts from the one the hub would start: the
      // configured runtime with its configured model and effort (`[orchestrator] model /
      // effort`), unless the caller named a runtime of its own.
      const o = infoRef.current?.orchestrator;
      const noOrchestrator = o
        ? !o.thread
        : !threadsRef.current.some((t) => t.is_orchestrator);
      // A device without admin chooses only the first one (`orchestrator.use` `first`),
      // with operate: switching one is admin's.
      if (
        id === "orch" &&
        noOrchestrator &&
        deviceScopes &&
        !deviceScopes.includes("admin") &&
        deviceScopes.includes("operate")
      ) {
        const orch = applicationCommands.find((c) => c.id === "orch");
        if (orch) command = firstOrchestratorCommand(orch);
      }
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
      // Never a click that does nothing: say why this device can't.
      else if (id === "orch")
        setError(
          noOrchestrator
            ? "This device can't choose the orchestrator: that needs the operate permission. Choose it on the computer running the hub, or pair this device again with more access."
            : "This device can't switch the orchestrator: that needs the admin permission. Switch it on the computer running the hub, or pair this device again with admin access.",
        );
    },
    [openOperation, commands, deviceScopes],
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
    if (needsYou && connected) void refreshInboxSources();
  }, [needsYou, connected, workspace, refreshInboxSources]);
  // The sidebar lists every workspace's threads, as the TUI's does: while it shows, the other
  // workspaces are re-read now and then, all of them from one `twr ws list --json --detail`.
  // (A foldable's left pane shows it all the time.)
  const sidebarReads = sidebarShown && connected && workspaces.length > 1;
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
      // Another workspace: its orchestrator, Needs you folded and the drawer closed.
      setDestination(undefined);
      setNeedsYou(false);
      setSelected(undefined);
      // What a dialog asks about is the workspace's it opened over: confirmed here, it would
      // act on this one's (a request's id, `r1`, is in both).
      setConfirmation(undefined);
      setLandRefused(undefined);
      setEvents([]);
      setInfo(undefined);
      setQueued([]);
      setPaths(undefined);
      setStaleHubs([]);
      setShellCwd(undefined);
      setShellJobs([]);
      setSection("chat");
      setSidebar(false);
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
      const detail = (
        event as CustomEvent<{ workspace?: string; action?: string }>
      ).detail;
      const next = detail?.workspace;
      // A notification's Brief me: the orchestrator's conversation, and its briefing.
      const brief = detail?.action === "brief";
      const show = () => {
        setSidebar(false);
        // What it opens is the page: a worker's drawer (a phone's peek) over it closes.
        setSelected(undefined);
        if (!brief) {
          openNeedsYou();
          return;
        }
        setSection("chat");
        setNeedsYou(false);
        setDestination(undefined);
        // Once connected to that workspace (a cold start, a switch): it waits for that.
        catchUpRef.current?.(next);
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
      if (event.type === "menu-catch-up") {
        setSection("chat");
        catchUpRef.current?.();
      }
      if (event.type === "menu-hands-free") {
        if (!voiceAvailable(hostApi))
          fail(
            "Hands-free needs this computer's microphone: open a workspace of this computer.",
          );
        else {
          setSection("chat");
          setHandsFreeRequest((n) => n + 1);
        }
      }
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
      setOpened(undefined);
  }, [destination, view.threads, connected, connecting]);
  // The drawer's one way to close (✕, its Esc, Esc from anywhere): `closeDrawer` below.
  const closeDrawerRef = useRef<() => void>(() => {});
  const closeSelected = useCallback(() => closeDrawerRef.current(), []);
  useAppShortcuts({
    connectionRef,
    liveView,
    setSearchOpen,
    actionRef,
    setQuery,
    setPalette,
    setSidebar,
    section,
    setSection,
    needsYou,
    setNeedsYou,
    setFocus,
    permitted,
    usagePanel,
    setUsagePanel,
    input,
    selected,
    closeSelected,
    destination,
    setDestination,
  });
  useEffect(() => {
    if (connected)
      void rpc("desktop.preferences", {
        pins,
        held: !!selected || hovering,
      }).catch(() => {});
  }, [pins, selected, hovering, connected, rpc]);
  useAnnouncements({
    connected,
    connecting,
    connectionError,
    workspace,
    listingRef,
    view,
    events,
    transcriptLoading,
    target,
    destination,
    result,
    operation,
  });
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
            openNeedsYou();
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
    const field = input.current;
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
    if (spoken && !connected) {
      fail("A dictated message waits for the hub: reconnect to send it.");
      return;
    }
    if (spoken && (draft.startsWith("/") || draft.startsWith("!"))) {
      reviewDictation(draftKey, draft);
      return;
    }
    if (!connected && (!journal || isCommandDraft(draft))) {
      fail("Not connected: reconnect to send this message.");
      return;
    }
    if (isSlashDraft(draft)) {
      await submitSlash(draft);
      return;
    }
    if (!target) {
      fail("Choose an orchestrator or open a thread before sending a message.");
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
        openNeedsYou();
        throw new Error(
          "Message not sent. Review the waiting requests and answer the exact item shown.",
        );
      }
      drafts.set(key, (old) => (old === draft ? "" : old));
      takeFiles();
      if (turnTo && !response.saved_offline)
        setAwaited({ thread: turnTo, endedBefore, at: Date.now() });
      // `thread.send` answers with the turn it started; none: the message waits in the
      // worker's queue (behind its turn, or until it is resumed), where Take back reaches it.
      const queued =
        !!destination &&
        !response.saved_offline &&
        response.queued !== undefined &&
        response.turn == null;
      const words = response.saved_offline
        ? "Message saved on this device. It sends when the hub reconnects."
        : isShellDraft(draft)
          ? "Shell command started"
          : queued
            ? response.parked
              ? `Queued: ${target.name} is parked, and gets it once resumed.`
              : `Queued: ${target.name} gets it after its current turn.`
            : "Message sent";
      announce(words);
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
      field?.focus();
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
    // Spoken approvals (shared/spokenApprovals.ts): only with this device's setting on and
    // a session the hub gave it; never otherwise.
    const voiceConfirm = approvals.on ? await approvals.param() : undefined;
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
        ...(voiceConfirm ? { voice_confirm: voiceConfirm } : {}),
      });
      if (response.action === "pending") {
        openNeedsYou();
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
  const shownOrchestratorEvents = orchestratorEvents.current;
  const spokenLately = () => [
    ...blocksOf(orchestratorEvents.current)
      .filter((b) => b.kind === "assistant")
      .slice(-3)
      .map((b) => b.text),
    ...announcements(view.threads),
  ];
  // Dictation fills the message box on screen (with its spoken origin), never another one:
  // a result that comes after the conversation changed is dropped.
  const dictationKey = useRef(draftKey);
  dictationKey.current = draftKey;
  const dictate = (text: string) => {
    const key = draftKey;
    if (dictationKey.current !== key) return;
    forgetAcceptedSuggestion();
    // On a phone the box shows once it holds a draft: rendered before it takes focus.
    flushSync(() => drafts.dictate(key, text));
    const field = input.current;
    field?.focus();
    // React applies the controlled value before placing the caret.
    requestAnimationFrame(() => {
      if (dictationKey.current !== key || !field?.isConnected) return;
      field.setSelectionRange(field.value.length, field.value.length);
    });
  };
  /** A spoken message the hub handed back: into the orchestrator's box, to send as typed. */
  const reviewSpoken = (text: string) => {
    // On screen (a phone shows the box once it holds a draft) before it takes focus.
    flushSync(() => {
      setDestination(undefined);
      drafts.set(workspace + ":orchestrator", (old) => appendDraft(old, text));
    });
    input.current?.focus();
  };
  /** The words of the orchestrator message this computer's speaker reads (by its ids), for
   * the voice dock: only from the orchestrator's conversation as last on screen. */
  const readingText = useCallback(
    (thread: string, seq: number) =>
      readingWords(shownOrchestratorEvents, thread, seq),
    [shownOrchestratorEvents],
  );
  // The sentence being read aloud, highlighted in the conversation
  // (docs/read-aloud.md#highlighting): what the speaker says, found in the orchestrator's
  // conversation as last on screen, or in the worker's on screen when it names that worker
  // (`/read N` in a dive). Its message body marks it; nothing else redraws.
  const [readingStore] = useState(() => new ReadingStore());
  const utterances = localSpeaker.utterance;
  useEffect(() => {
    const update = () => {
      const utterance = utterances.get();
      readingStore.set(
        readingTarget(
          destination && utterance?.thread === destination
            ? presentedEvents
            : shownOrchestratorEvents,
          utterance,
          readingStore.get()?.id,
        ),
      );
    };
    update();
    return utterances.subscribe(update);
  }, [
    readingStore,
    utterances,
    shownOrchestratorEvents,
    destination,
    presentedEvents,
  ]);
  // The tray's Start hands-free (desktop/tray.ts): the dock starts it once it is on screen.
  const [handsFreeRequest, setHandsFreeRequest] = useState(0);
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
        case "Land": {
          // `/land [thread]`: the hub's card asks before anything merges.
          const target = named(thread(args));
          if (!target) throw new Error("Choose a thread to land.");
          await land(target.id);
          break;
        }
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
              "The orchestrator runs no loop: name another thread.",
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
  // Queue changes belong to the open conversation. Previews only list messages.
  const takeBack = (message: Json) =>
    queueAction(message, () => withdrawMessage(message));
  const sendNow = (message: Json) =>
    queueAction(message, () => sendMessageNow(message));
  async function withdrawMessage(message: Json) {
    const thread = target?.id;
    try {
      const response = await rpc("message.withdraw", {
        thread,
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
    const thread = target?.id;
    try {
      const response = await rpc("message.send_now", {
        thread,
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
  const workers = useMemo(
    () => view.threads.filter((t) => !t.is_orchestrator),
    [view.threads],
  );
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
  const attentionFor = useCallback(
    (id: string) => attentionByThread.get(id) || noAttention,
    [attentionByThread],
  );
  /** The worker drawer's tab, for the thread it was chosen for (any other opening shows its
   * details). */
  const [drawerTab, setDrawerTab] = useState<{
    thread: string;
    tab: DrawerTab;
  }>();
  /** A crew chip's click: the worker's drawer, beside the conversation, at what it says now.
   * Again: it closes. */
  const showWorker = useCallback((id: string) => {
    drawerOpener.current = { thread: id, chip: true };
    setDrawerTab({ thread: id, tab: "transcript" });
    setSelected((old) => (old === id ? undefined : id));
  }, []);
  /** A worker's box in the conversation (⤢, or a click): its drawer, staying open. */
  const openWorker = useCallback((id: string, from?: HTMLElement | null) => {
    drawerOpener.current = { thread: id, element: from };
    setDrawerTab({ thread: id, tab: "transcript" });
    setSelected(id);
  }, []);
  /** What opened the worker drawer (a crew chip, a box's ⤢), which gets focus back as it
   * closes: the element, or else the chip of that thread. */
  const drawerOpener = useRef<{
    thread: string;
    element?: HTMLElement | null;
    /** A crew chip opened it (its click). */
    chip?: boolean;
  }>(undefined);
  // Closed, or opened another way (the details toggle, a loop): no opener to go back to.
  useEffect(() => {
    if (drawerOpener.current?.thread !== selected)
      drawerOpener.current = undefined;
  }, [selected]);
  const drawerReturn = useCallback((thread: string) => {
    const opener = drawerOpener.current;
    if (opener?.thread !== thread) return null;
    if (opener.element?.isConnected) return opener.element;
    const quoted = thread.replace(/["\\]/g, "\\$&");
    const boxes = document.querySelectorAll<HTMLElement>(
      `.worker-open[data-thread="${quoted}"]`,
    );
    return (
      (opener.element !== undefined ? boxes[boxes.length - 1] : undefined) ||
      document.querySelector<HTMLElement>(`.crew-chip[data-thread="${quoted}"]`)
    );
  }, []);
  /** Closes the thread drawer, giving focus back to what opened it (a crew chip, a box's
   * ⤢), else the details toggle of the worker's own conversation, else the message box. */
  const closeDrawer = () => {
    if (!selected) return;
    const back = drawerReturn(selected);
    // Gone (and, as a sheet, the page it made inert back) before focus goes back.
    flushSync(() => setSelected(undefined));
    if (back?.isConnected) back.focus();
    else if (selected === destination && section === "chat")
      detailsToggle.current?.focus();
    else input.current?.focus();
  };
  closeDrawerRef.current = closeDrawer;
  const workerBoxes = useMemo<WorkerBoxes>(
    () => ({
      open: openWorker,
      attentionFor,
      thread: (id) => view.threads.find((t) => t.id === id),
    }),
    [openWorker, attentionFor, view.threads],
  );
  const showThreadList = useCallback(() => setSidebar(true), []);
  const openThread = useCallback((id: string) => {
    setDestination(id);
    setSection("chat");
    setSelected(undefined);
    // From the drawer (or Enter on its card already selected): it closes, at any width.
    setSidebar(false);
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
    if (name === workspace) {
      // Somewhere to go from the drawer: it closes, at any width. A switch closes it as it
      // starts (`connect`), not again at its end: you may have opened it since.
      setSidebar(false);
      return show(thread, talk, then);
    }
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
      openNeedsYou();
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
      const landing = answer === "Land" && !!landOf(item);
      if (landing) landAnswers.current.add(item.attn_id);
      try {
        await rpc("attention.respond", {
          attn_id: item.attn_id,
          revision: item.revision,
          answer,
          ...(message ? { message } : {}),
        });
      } catch (error) {
        landAnswers.current.delete(item.attn_id);
        throw error;
      }
    },
    [liveAnswerCheck, rpc],
  );
  // Landing (land.ts): `thread.land` raises the hub's card, or says why it can't. What it
  // refuses, then or once Land was answered here, is shown with its sentence.
  const [landRefused, setLandRefused] = useState<LandRefusal[]>();
  /** The land cards this window answered with Land. */
  const landAnswers = useRef(new Set<string>());
  const landing = useRef(false);
  /** A device's own list says whether its hub lands; this computer's hub that has requests
   * is one that lands (they came together). */
  const mayLand =
    connected &&
    permitted("operate") &&
    (deviceScopes
      ? !!allowedMethods?.includes("thread.land")
      : hubRequests !== undefined);
  async function land(id: string) {
    if (landing.current) return;
    try {
      liveAnswerCheck();
    } catch (error) {
      // Nothing about the thread: not a refusal to send it.
      return fail(error);
    }
    landing.current = true;
    try {
      await rpc("thread.land", { threads: [id] });
      // Its card is the attention dock's; behind others, the dock's whole list.
      if (view.attention.length) openNeedsYou();
      else setSection("chat");
      if (inspectorOverlays) setSelected(undefined);
    } catch (error) {
      const why = errorMessage(error);
      if (!connectionRef.current || /unknown method|not allowed/i.test(why))
        fail(error);
      else
        setLandRefused([
          {
            thread: id,
            name: view.threads.find((t) => t.id === id)?.name || id,
            why,
          },
        ]);
    } finally {
      landing.current = false;
    }
  }
  useEffect(
    () =>
      hostApi.onEvent((event) => {
        if (event.type !== "control") return;
        const answer = refusedLandings(event.event);
        if (answer && landAnswers.current.delete(answer.attnId))
          setLandRefused(answer.refused);
      }),
    [hostApi],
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
  // Spoken approvals and briefings (docs/voice.md): this device's own words, said through
  // its host (shared/localSpeech.ts), and the confirmation exchange the voice dock (which
  // hears) and the attention dock (whose card has Confirm) share.
  const [spokenApprovalsOn, setSpokenApprovalsOn] =
    useState(readSpokenApprovals);
  useEffect(() => onSpokenApprovals(setSpokenApprovalsOn), []);
  const ownVoice = useMemo(() => new OwnVoice(localSpeech(hostApi)), [hostApi]);
  useEffect(() => () => ownVoice.stop(), [ownVoice]);
  const ownState = useSyncExternalStore(
    useCallback(
      (listener: () => void) => ownVoice.subscribe(listener),
      [ownVoice],
    ),
    () => ownVoice.state,
  );
  const [approvalsVersion, approvalsChanged] = useReducer(
    (n: number) => n + 1,
    0,
  );
  const approvals = useMemo(
    () =>
      new SpokenApprovals({
        rpc: (method, params) => rpc(method, params),
        say: (text, kind) => ownVoice.say(text, kind),
        // A proposal that ended (left, turned off, another workspace) while its read-back
        // was said: the read-back stops with it.
        stopReadback: () => {
          if (ownVoice.state.kind === "readback") ownVoice.stop();
        },
        chime: () => void playChime(),
        notice: (text) => setNotice(text),
        onChange: approvalsChanged,
      }),
    [ownVoice, rpc],
  );
  useEffect(
    () => approvals.setEnabled(spokenApprovalsOn),
    [approvals, spokenApprovalsOn],
  );
  // Another hub, workspace or connection: the session was the old connection's, and what
  // waited for a confirmation ends with it.
  useEffect(
    () => () => {
      void approvals.cancel("left");
      approvals.forget();
    },
    [approvals, hostId, workspace, connected],
  );
  // Another hub or workspace: what this device was saying of the old one stops.
  useEffect(() => () => ownVoice.stop(), [ownVoice, hostId, workspace]);
  // The request answered, withdrawn or raised again elsewhere: its proposal ends.
  useEffect(
    () => approvals.itemsChanged(view.attention),
    [approvals, view.attention],
  );
  const approval = approvals.state;
  // Requests as the docks show them: with the hub's word that one is answered on screen
  // only, from a spoken message's hand-back, when the request itself doesn't say.
  const dockAttention = useMemo(
    () =>
      approvals.screenOnly.size
        ? view.attention.map((item) =>
            !item.screen_only && approvals.screenOnly.has(item.attn_id)
              ? { ...item, screen_only: approvals.screenOnly.get(item.attn_id) }
              : item,
          )
        : view.attention,
    // The map changes with the approvals' version.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [view.attention, approvals, approvalsVersion],
  );
  /** The Confirm button: the request's own answer, at the revision read back. */
  const confirmApproval = useCallback(
    (item: Attention) => {
      const option = approvals.state?.proposal.option;
      if (!option) return Promise.resolve();
      // A failure is shown here, not only on the card: the card is gone once it ends.
      return approvals
        .confirmByButton((pinned) => respond(pinned, option), item)
        .catch((e) => {
          fail(e);
          throw e;
        });
    },
    [approvals, respond, fail],
  );
  const cancelApproval = useCallback(
    () => void approvals.cancel("never mind"),
    [approvals],
  );
  const approvalCard = (variant: "dock" | "sheet") =>
    approval && (
      <VoiceConfirmCard
        approval={approval}
        item={view.attention.find(
          (item) => item.attn_id === approval.proposal.attn_id,
        )}
        threadName={
          approval.proposal.thread_name ||
          view.threads.find((t) => t.id === approval.proposal.thread)?.name ||
          "a thread"
        }
        readOnly={!connected || !permitted("operate")}
        variant={variant}
        onConfirm={confirmApproval}
        onCancel={cancelApproval}
      />
    );
  // Briefings: kept for this session, each in the orchestrator conversation it was asked in,
  // newest last; never sent to the hub's conversation. Read aloud on this device even with
  // live reading off.
  const [briefings, setBriefings] = useState<readonly LocalBriefing[]>([]);
  const [briefingSaid, setBriefingSaid] = useState("");
  /** When each workspace's last Catch me up was made: the next one says what finished since. */
  const caughtUp = useRef<Record<string, string>>({});
  // With spoken approvals on, a briefing says only the hub's own words (a worker's report
  // stays on screen), and hands-free doesn't hear it even listening while speaking: nothing
  // read aloud can pass for an answer (docs/voice.md#briefings).
  const readBriefing = useCallback(
    (item: LocalBriefing) => {
      if (item.briefing)
        void ownVoice.read(
          briefingSpeech(item.briefing, { trusted: spokenApprovalsOn }),
          { kind: "briefing", id: item.id, strict: spokenApprovalsOn },
        );
    },
    [ownVoice, spokenApprovalsOn],
  );
  /** Changes with the hub, workspace or connection: a briefing asked before reads nothing. */
  const briefingScope = useRef(0);
  useEffect(() => {
    briefingScope.current++;
  }, [hostId, workspace, connected]);
  // A new orchestrator conversation (a reset or `/clear`, a switch with `twr orchestrator
  // use`, here or from another client): the old one's briefings go with it, one being read
  // stops, and one still waiting for its answer is neither shown nor read.
  const briefingConversation = useRef<BriefingConversation>(undefined);
  useEffect(() => {
    const now = { host: hostId, workspace, orchestrator: orchestrator?.id };
    const before = briefingConversation.current;
    const ended = conversationEnded(before, now);
    // A moment with no orchestrator known (a view being loaded) keeps the last one's place.
    if (
      now.orchestrator ||
      before?.host !== hostId ||
      before?.workspace !== workspace
    )
      briefingConversation.current = now;
    if (!ended) return;
    briefingScope.current++;
    // Only a briefing of the conversation that ended can be under way: another workspace's
    // or hub's stopped when it changed, and the new conversation's has not been asked yet.
    if (ownVoice.state.kind === "briefing") ownVoice.stop();
    setBriefings((old) => withoutConversation(old, ended));
  }, [hostId, workspace, orchestrator?.id, ownVoice]);
  /** A briefing asked before the hub was connected (the tray's Catch Me Up as twr starts,
   * a notification's Brief me): asked once it is, on the workspace it was meant for. */
  const [pendingBriefing, setPendingBriefing] = useState<{
    kind: BriefingKind;
    workspace?: string;
  }>();
  const brief = useCallback(
    async (kind: BriefingKind, target?: string) => {
      if (!connected || (target && target !== workspace)) {
        setPendingBriefing({ kind, workspace: target });
        return;
      }
      // A spoken approval waiting ends first: a briefing never talks over a read-back, nor
      // through the window to confirm.
      if (approvals.state) await approvals.cancel("left");
      // It shows in the orchestrator's conversation.
      setSection("chat");
      setNeedsYou(false);
      setDestination(undefined);
      const scope = briefingScope.current;
      const asked = askBriefing(kind, {
        workspace,
        orchestrator: orchestrator?.id,
      });
      setBriefings((old) => withBriefing(old, asked));
      const since =
        kind === "catch_up" ? caughtUp.current[workspace] : undefined;
      try {
        const result = (await rpc("briefing", {
          kind,
          ...(since ? { since } : {}),
        })) as unknown as Briefing;
        // Another hub, workspace or orchestrator conversation meanwhile: this one is not
        // read over it (and, its conversation ended, not shown either).
        if (scope !== briefingScope.current) {
          setBriefings((old) =>
            updateBriefing(old, {
              ...asked,
              error: "Not read: the workspace changed meanwhile.",
            }),
          );
          return;
        }
        if (kind === "catch_up" && typeof result.generated_at === "string")
          caughtUp.current[workspace] = result.generated_at;
        const done = { ...asked, briefing: result };
        setBriefings((old) => updateBriefing(old, done));
        setBriefingSaid(`Briefing: ${result.summary}`);
        readBriefing(done);
      } catch (e) {
        setBriefings((old) =>
          updateBriefing(old, { ...asked, error: errorMessage(e) }),
        );
      }
    },
    [connected, workspace, orchestrator?.id, rpc, readBriefing, approvals],
  );
  useEffect(() => {
    if (!pendingBriefing) return;
    if (
      connected &&
      (!pendingBriefing.workspace || pendingBriefing.workspace === workspace)
    ) {
      setPendingBriefing(undefined);
      void brief(pendingBriefing.kind);
      return;
    }
    const timer = setTimeout(() => {
      setPendingBriefing(undefined);
      fail("A briefing needs the hub: connect to the workspace first.");
    }, BRIEFING_WAIT_MS);
    return () => clearTimeout(timer);
  }, [pendingBriefing, connected, workspace, brief, fail]);
  catchUpRef.current = (target?: string) => void brief("catch_up", target);
  const shownBriefings = useMemo(
    () => briefingsOf(briefings, workspace, orchestrator?.id),
    [briefings, workspace, orchestrator?.id],
  );
  const briefingEnv = useMemo<BriefingEnv>(
    () => ({
      threads: view.threads,
      own: ownState,
      canRead: ownVoice.available,
      onOpenThread: (id) => openWorker(id),
      onRead: readBriefing,
      onControl: (control) => {
        // A phone's tick for Quiet and Skip, as the dock's (phoneControls.ts).
        if (control !== "repeat") hostApi.nativeVoice?.phone?.haptic("tick");
        void ownVoice.control(control);
      },
    }),
    [ownState, view.threads, ownVoice, openWorker, readBriefing, hostApi],
  );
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
  // Where a toast goes: under the header, the crew and the status strip, so that it never
  // covers their controls (`--toast-top`).
  useLayoutEffect(() => {
    if (!error && !notice) return;
    const main = document.getElementById("twr-main");
    if (!main?.getBoundingClientRect) return;
    const parts = () =>
      [
        ...main.querySelectorAll<HTMLElement>(
          ":scope > .topbar, :scope > .crew, :scope > .status-strip",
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
    setDrawerTab({ thread: id, tab: "details" });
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
          if (!found) openNeedsYou();
          else if (nav.section === "chat" && nav.destination === found.id) {
            // The conversation shows its thread's requests above the transcript.
          } else if (nav.narrow) openNeedsYou();
          else {
            setDrawerTab({ thread: found.id, tab: "details" });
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
  // The app's own places, which no hub method opens: the thread grid (⌘G), Needs you and the
  // sidebar (⌘B). They lead the list.
  const viewCommands: Command[] = useMemo(() => {
    const mod =
      document.documentElement.dataset.platform === "darwin" ? "⌘" : "Ctrl ";
    return [
      {
        id: "view:grid",
        title: "Thread grid",
        description: `Every thread in this workspace as a card (${mod}G).`,
        group: "View",
        fields: [],
      },
      {
        id: "view:needs-you",
        title: "Needs you",
        description:
          "Every request waiting on you, in every workspace, as cards.",
        group: "View",
        fields: [],
      },
      {
        id: "view:sidebar",
        title: "Workspaces and threads",
        description: `The sidebar: every workspace and its threads, Manage and Settings (${mod}B).`,
        group: "View",
        fields: [],
      },
      {
        id: "voice:catch-up",
        title: "Catch me up",
        description:
          "A briefing: a line per thread, in the conversation and read aloud.",
        group: "Voice",
        fields: [],
      },
      {
        id: "voice:needs-me",
        title: "What needs me",
        description:
          "A briefing of what waits for you, in the conversation and read aloud.",
        group: "Voice",
        fields: [],
      },
    ];
  }, []);
  const runView = (id: string) => {
    setPalette(false);
    if (id === "voice:catch-up") void brief("catch_up");
    else if (id === "voice:needs-me") void brief("needs_me");
    else if (id === "view:grid") setSection("grid");
    else if (id === "view:needs-you") openNeedsYou();
    else if (id === "view:sidebar") setSidebar(true);
  };
  const matching = [
    ...viewCommands.filter(paletteMatches),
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
  /** The conversation's less common actions, in the header's "⋯" menu. */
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
  /** The header's "⋯" menu: a worker's details (beside its conversation), the
   * conversation's actions, then New thread, search, the thread grid and the shell. */
  const headerMenu: MenuItem[] = [
    ...(section === "chat" &&
    destination &&
    target &&
    document.documentElement.dataset.mobile !== "true"
      ? [
          {
            key: "details",
            label: "Thread details",
            pressed: selected === target.id,
            onSelect: () =>
              setSelected((id) => (id === target.id ? undefined : target.id)),
          },
        ]
      : []),
    ...conversationMenu,
    {
      key: "new",
      label: "New thread",
      icon: <Plus size={16} aria-hidden="true" />,
      dialog: true,
      disabled: !permitted("operate"),
      group: section === "chat",
      onSelect: () => action("new"),
    },
    {
      // Every workspace's and hub's requests, even with none here (no dock to expand).
      key: "needs-you",
      label: "Needs you",
      icon: <Bell size={16} aria-hidden="true" />,
      pressed: section === "chat" && needsYou,
      onSelect: () =>
        section === "chat" && needsYou ? setNeedsYou(false) : openNeedsYou(),
    },
    {
      key: "search",
      label: "Search conversations",
      icon: <Search size={16} aria-hidden="true" />,
      dialog: true,
      disabled: !connected,
      onSelect: () => setSearchOpen(true),
    },
    {
      key: "grid",
      label: "Thread grid",
      icon: <LayoutGrid size={16} aria-hidden="true" />,
      pressed: section === "grid",
      onSelect: () => setSection((old) => (old === "grid" ? "chat" : "grid")),
    },
    {
      key: "shell",
      label: "Open shell",
      icon: <TerminalSquare size={16} aria-hidden="true" />,
      disabled: !permitted("terminal"),
      onSelect: openShell,
    },
  ];
  /** Opens a thread's conversation with its message box ready to type in. */
  function openFull(id: string) {
    flushSync(() => {
      openThread(id);
      if (phoneTalk) setPhoneInputState("type");
    });
    input.current?.focus();
  }
  /** Asks, then drops an open request: its threads go on. */
  const dropRequest = (request: OpenRequest) =>
    setConfirmation({
      title: `Drop “${request.title}”?`,
      detail:
        "twr stops tracking this request. Its threads and their work stay as they are.",
      action: "Drop request",
      destructive: true,
      run: () =>
        void rpc("request.drop", { id: request.id })
          .then(refreshRequests)
          .catch(fail),
    });
  /** A thread's less common actions, each opening its form (the hub confirms). */
  function threadMenu(thread: string, hints = false): MenuItem[] {
    const base = mayLand
      ? landableOn(view.threads.find((t) => t.id === thread))
      : undefined;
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
    return [
      ...(base
        ? [
            {
              key: "land",
              label: `Land on ${base}…`,
              icon: <GitMerge size={16} aria-hidden="true" />,
              hint: hints ? "Merge its commits, once you confirm." : undefined,
              dialog: true,
              onSelect: () => void land(thread),
            },
          ]
        : []),
      ...entries
        .filter(([id]) => has(id) && (hints ? id !== "rename" : id !== "trim"))
        .map(([id, label, hint, icon]) => ({
          key: id,
          label,
          icon,
          hint: hints ? hint : undefined,
          dialog: true,
          danger: id === "delete",
          onSelect: () => action(id, { thread }, { fixed: true }),
        })),
    ];
  }
  // The crew pinned as a rail (Settings › Layout & text) in a wide window; a strip otherwise.
  const crewRail =
    (layout.crew === "rail" ||
      (layout.crew === "auto" && !inspectorOverlays)) &&
    !narrow &&
    document.documentElement.dataset.mobile !== "true";
  /** Something lies over the conversation: a modal dialog, the sidebar drawer, the command
   * palette, or the inspector where it overlays it. The attention dock's and Needs you's
   * cards answer nothing meanwhile, and their 600 ms start again once it is gone. */
  const obscured =
    sidebarModal ||
    palette ||
    !!operation ||
    !!confirmation ||
    !!landRefused ||
    workspaceModal ||
    !!loopEditor ||
    searchOpen ||
    (inspectorOverlays && !!selectedThread) ||
    (phone && handsFreeSheet);
  /** What waits on you on other hubs (a phone's or a remote window's other connections). */
  const otherHubsWaiting = inboxSources
    .filter((source) => source.hubId !== hostId)
    .reduce((sum, source) => sum + source.attention.length, 0);
  /** Needs you, every workspace's requests: the attention dock's expanded view. */
  const needsYouView = () => (
    <NeedsYouView
      hostId={hostId}
      connected={connected}
      hasLiveSnapshot={hasLiveSnapshot}
      journal={journal}
      workspace={workspace}
      inboxSources={inboxSources}
      info={info}
      view={view}
      inboxRefreshing={inboxRefreshing}
      refreshInboxSources={refreshInboxSources}
      connect={connect}
      openNeedsYou={openNeedsYou}
      obscured={obscured}
      permitted={permitted}
      respond={respond}
      dismissAttention={dismissAttention}
      rpc={rpc}
      fail={fail}
    />
  );
  /** A phone talks by default: the Talk button in place of the message box, which shows
   * once ⌨ Type is chosen or it holds a draft (dictated, or typed before). Without a
   * microphone here the box is the input, as on the desktop. */
  const phoneTalk = phone && voiceAvailable(hostApi);
  // Shown while it holds focus (a dictated draft backspaced away while editing stays, the
  // keyboard up) or files for this conversation, as well as a draft.
  const composerHidden =
    phoneTalk &&
    phoneInput === "voice" &&
    !hasDraft &&
    !composerFocused &&
    !hasFiles;
  /** The thumb zone in the order it is seen: with the Talk row, the message box above it;
   * otherwise the voice dock puts itself in the box (`voiceSlots`) and draws nothing of its
   * own here but the hands-free sheet. Keyed, so neither remounts as they swap. */
  const thumbZone = (dock: ReactNode, box: ReactNode) =>
    phoneTalk && phoneInput === "voice" ? [box, dock] : [dock, box];
  /** ⌨ Type, or back to the Talk button: the message box, focused within the tap so the
   * keyboard opens; or the Talk button, the keyboard closed. */
  const choosePhoneInput = (next: PhoneInput) => {
    savePhoneInput(next);
    if (next === "type") {
      flushSync(() => setPhoneInputState(next));
      input.current?.focus();
      return;
    }
    setPhoneInputState(next);
    if (onDismissKeyboard) onDismissKeyboard();
    else (document.activeElement as HTMLElement | null)?.blur?.();
  };
  const shell = (
    <div
      className={`app ${sidebar ? "" : "sidebar-hidden"} ${crewRail ? "crew-pinned" : ""} ${phone ? "phone" : ""}`}
      style={rootStyle}
      data-input={
        phoneTalk ? (phoneInput === "type" ? "type" : "voice") : undefined
      }
      data-composer={composerHidden ? "hidden" : undefined}
    >
      <button
        type="button"
        className="skip-link"
        onClick={() => {
          const composer = input.current;
          const talk = document.querySelector<HTMLElement>("[data-voice-talk]");
          if (section === "chat" && composerHidden && talk) talk.focus();
          else if (composer && !composer.disabled && section === "chat")
            composer.focus();
          else document.getElementById("twr-main")?.focus();
        }}
      >
        Skip to{" "}
        {section !== "chat"
          ? "main content"
          : composerHidden
            ? "Talk button"
            : "message composer"}
      </button>
      <Sidebar
        sidebar={sidebar}
        setSidebar={setSidebar}
        sidebarRef={sidebarRef}
        sidebarModal={sidebarModal}
        section={section}
        setSection={setSection}
        view={view}
        workers={workers}
        visible={visible}
        focus={focus}
        setFocus={setFocus}
        parked={parked}
        setParked={setParked}
        entries={entries}
        collapsed={collapsed}
        toggleCollapsed={toggleCollapsed}
        destination={destination}
        openIn={openIn}
        connecting={connecting}
        connected={connected}
        attentionFor={attentionFor}
        selected={selected}
        pins={pins}
        selectThread={selectThread}
        openThread={openThread}
        showLoop={showLoop}
        offerReview={offerReview}
        setWorkspaceModal={setWorkspaceModal}
        visibleNav={visibleNav}
        setQuery={setQuery}
        setPalette={setPalette}
        version={paths?.version}
        setHovering={setHovering}
        actions={phone ? headerMenu : undefined}
      />
      <main className="main-shell" id="twr-main" tabIndex={-1}>
        <AppHeader
          sidebar={sidebar}
          setSidebar={setSidebar}
          section={section}
          setSection={setSection}
          destination={destination}
          setDestination={setDestination}
          target={target}
          workspace={workspace}
          entries={entries}
          openWorkspace={(id) => openIn(id)}
          manageWorkspaces={() => setWorkspaceModal(true)}
          connected={connected}
          headerAccessory={headerAccessory}
          speaking={
            section !== "chat" && speakerPlaying(localSpeaker.info) ? (
              <SpeakingIndicator
                host={hostApi}
                rpc={rpc}
                speaker={localSpeaker}
                onError={fail}
              />
            ) : undefined
          }
          hostApi={hostApi}
          rpc={rpc}
          usageRevision={usageRevision}
          detailsToggle={detailsToggle}
          selected={selected}
          setSelected={setSelected}
          menu={headerMenu}
          openPalette={() => {
            setQuery("");
            setPalette(true);
          }}
          otherHubsWaiting={otherHubsWaiting}
          needsYou={section === "chat" && needsYou}
          openNeedsYou={openNeedsYou}
          closeNeedsYou={() => setNeedsYou(false)}
          phone={phone}
        />
        {section === "chat" && !crewRail && (
          <CrewStrip
            workers={workers}
            attentionFor={attentionFor}
            selected={selected}
            destination={destination}
            onOpen={showWorker}
            onMore={showThreadList}
          />
        )}
        <StatusStrip items={notices} />
        <div className="work-area">
          {section === "chat" && crewRail && (
            <CrewStrip
              rail
              workers={workers}
              attentionFor={attentionFor}
              selected={selected}
              destination={destination}
              onOpen={showWorker}
              onMore={showThreadList}
            />
          )}
          <div className="content-column">
            {layout.autoRecap && (
              <AwayRecap
                key={JSON.stringify([hostId, workspace])}
                visible={section === "chat" && !destination && !needsYou}
                loaded={hasLiveSnapshot.current}
                view={view}
                connected={connected}
                rpc={rpc}
                open={openWorker}
                review={(id) => {
                  const request = view.attention.find((a) => a.attn_id === id);
                  if (!request) return;
                  flushSync(() => setNeedsYou(true));
                  const key = id + ":" + request.revision;
                  const row = [
                    ...document.querySelectorAll<HTMLElement>(
                      ".attention-dock [data-inbox-key]",
                    ),
                  ].find((el) => el.dataset.inboxKey === key);
                  row?.scrollIntoView({ block: "center" });
                  row
                    ?.querySelector<HTMLElement>(".attention-card")
                    ?.focus({ preventScroll: true });
                }}
              />
            )}
            {section === "chat" && !destination && (
              <RequestStrip
                requests={stripRequests}
                openThread={openWorker}
                onDrop={
                  connected &&
                  (!deviceScopes || allowedMethods?.includes("request.drop"))
                    ? dropRequest
                    : undefined
                }
              />
            )}
            {section === "chat" && (
              <>
                <WorkerBoxContext.Provider value={workerBoxes}>
                  <BriefingContext.Provider value={briefingEnv}>
                    <ReadingContext.Provider value={readingStore}>
                      <Conversation
                        key={target?.id || "orchestrator"}
                        onStopReading={stopReading}
                        events={presentedEvents}
                        showTools={showTools}
                        showThinking={showThinking}
                        loading={transcriptLoading && !presentedEvents.length}
                        error={transcriptError || earlierError}
                        earlier={
                          earliestTurn && earliestTurn > 1 ? earlier : undefined
                        }
                        earlierBusy={earlierBusy}
                        target={conversationTarget}
                        working={working}
                        animate={animate}
                        threads={conversationThreads}
                        onSetup={setupOrchestrator}
                        connected={connected}
                        summaries={assistance.summaries}
                        onError={fail}
                        sentImage={uploads.sentImage}
                        onVisibleRoutines={setVisibleRoutines}
                        openRequests={openRequests}
                        briefings={destination ? undefined : shownBriefings}
                        offer={
                          destination &&
                          target &&
                          offersReview(target, offerReview, view.attention)
                            ? target
                            : undefined
                        }
                      />
                    </ReadingContext.Provider>
                  </BriefingContext.Provider>
                </WorkerBoxContext.Provider>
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
                  <QueuedMessages
                    queued={queued}
                    queueInfo={queueInfo}
                    actions={{ queueBusy, takeBack, sendNow, setConfirmation }}
                  />
                )}
                <ShellRuns
                  shellJobs={shellJobs}
                  action={action}
                  setShellJobs={setShellJobs}
                />
                <AttentionDock
                  items={dockAttention}
                  scope={`${hostId}:${workspace}`}
                  loaded={hasLiveSnapshot.current}
                  threads={view.threads}
                  readOnly={!connected || !permitted("operate")}
                  onRespond={respond}
                  onDismiss={dismissAttention}
                  rpc={rpc}
                  fail={fail}
                  expanded={needsYou}
                  setExpanded={setNeedsYou}
                  expandedView={needsYou ? needsYouView : undefined}
                  obscured={obscured}
                  approval={
                    approval && {
                      state: approval,
                      onConfirm: confirmApproval,
                      onCancel: cancelApproval,
                    }
                  }
                />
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
                {thumbZone(
                  <VoiceDock
                    key="voice"
                    context={draftKey + ":" + target?.id}
                    host={hostApi}
                    workspace={workspace}
                    rpc={rpc}
                    connected={connected}
                    allowed={permitted("operate") && Boolean(target)}
                    conversationAllowed={Boolean(orchestrator)}
                    submit={submitVoice}
                    draft={dictate}
                    hint={voiceHintWords}
                    manualContext={{
                      threads: selectedThread
                        ? [selectedThread, ...view.threads]
                        : view.threads,
                      workspace,
                    }}
                    spoken={spokenLately}
                    edit={reviewSpoken}
                    onError={fail}
                    readingText={readingText}
                    orchestratorBusy={
                      !!orchestrator &&
                      ["running", "background"].includes(orchestrator.status)
                    }
                    openSettings={() => setSection("speech")}
                    handsFreeRequest={handsFreeRequest}
                    onHandsFreeRequest={() => setHandsFreeRequest(0)}
                    approvals={approvals}
                    approval={approval}
                    ownVoice={ownVoice}
                    briefing={(kind) => void brief(kind)}
                    spokenApprovals={{
                      on: spokenApprovalsOn,
                      set: saveSpokenApprovals,
                    }}
                    phone={
                      phoneTalk
                        ? {
                            typing: phoneInput === "type",
                            setTyping: (typing) =>
                              choosePhoneInput(typing ? "type" : "voice"),
                            onSheet: setHandsFreeSheet,
                            place:
                              entries.find((entry) => entry.current)?.name ||
                              workspace,
                            confirm: approvalCard("sheet"),
                            attention: (
                              <SheetAttention
                                items={dockAttention}
                                threads={view.threads}
                                readOnly={!connected || !permitted("operate")}
                                onRespond={respond}
                                onDismiss={dismissAttention}
                                rpc={rpc}
                                fail={fail}
                              />
                            ),
                          }
                        : undefined
                    }
                    localSpeaker={localSpeaker}
                    waiting={dockAttention.length}
                    slots={voiceSlots ?? null}
                  />,
                  <Composer
                    key="composer"
                    drafts={drafts}
                    draftKey={draftKey}
                    memory={composer}
                    input={input}
                    hostApi={hostApi}
                    operate={permitted("operate")}
                    connected={connected}
                    journal={journal}
                    sending={sending}
                    workspace={workspace}
                    target={target}
                    destination={destination}
                    setDestination={(id) => {
                      setSelected(undefined);
                      setDestination(id);
                      if (phoneTalk) setPhoneInputState("type");
                    }}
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
                    onDismissKeyboard={onDismissKeyboard}
                    fail={fail}
                    onVoiceSlots={setVoiceSlots}
                    modelPicker={
                      <ModelPicker
                        target={target}
                        kind={
                          target?.is_orchestrator ? "orchestrator" : "thread"
                        }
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
                  />,
                )}
              </>
            )}
            {section === "grid" && (
              <ThreadGrid
                focus={focus}
                setFocus={setFocus}
                parked={parked}
                setParked={setParked}
                visible={visible}
                attentionFor={attentionFor}
                destination={destination}
                selected={selected}
                pins={pins}
                selectThread={selectThread}
                openThread={openThread}
                narrow={narrow}
                showLoop={showLoop}
                offerReview={offerReview}
                view={view}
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
                canOperate={permitted("operate")}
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
          {selectedThread && drawerSheet && (
            // Where the drawer is a sheet from the bottom (a phone, a narrow window), it
            // lies over a scrim, which stays reachable while the sheet is modal: a tap
            // there closes it, focus back to what opened it.
            <button
              type="button"
              className="worker-drawer-scrim"
              aria-label="Dismiss thread details"
              tabIndex={-1}
              data-modal-keep
              onClick={(event) => {
                // The second click of a double click whose first opened the sheet (on a
                // crew chip, now under the scrim) is not a tap on the scrim.
                if (event.detail > 1) return;
                closeDrawer();
              }}
            />
          )}
          {selectedThread && (
            <Inspector
              selectedThread={selectedThread}
              destination={destination}
              section={section}
              notice={notice}
              error={error}
              noticeInInspector={noticeInInspector}
              setNotice={setNotice}
              openTerminal={openTerminal}
              has={has}
              pins={pins}
              togglePin={togglePin}
              action={action}
              threadMenu={threadMenu}
              target={target}
              permitted={permitted}
              connected={connected}
              rpc={rpc}
              fail={fail}
              hostApi={hostApi}
              attentionFor={attentionFor}
              respond={respond}
              dismissAttention={dismissAttention}
              loopFocus={loopFocus}
              setLoopFocus={setLoopFocus}
              tab={
                drawerTab?.thread === selectedThread.id
                  ? drawerTab.tab
                  : "details"
              }
              setTab={(tab) => setDrawerTab({ thread: selectedThread.id, tab })}
              openFull={openFull}
              land={mayLand ? land : undefined}
              onClose={closeDrawer}
              sheet={drawerSheet}
              queueRefresh={queueRefresh}
            />
          )}
        </div>
        {terminals.length > 0 && (
          <TerminalDock
            terminals={terminals}
            terminalVisible={terminalVisible}
            setTerminalVisible={setTerminalVisible}
            activeTerminal={activeTerminal}
            setActiveTerminal={setActiveTerminal}
            setConfirmation={setConfirmation}
            terminalSnapshots={terminalSnapshots}
            hostApi={hostApi}
            setTerminals={setTerminals}
            fail={fail}
          />
        )}
      </main>
      <span className="sr-only" role="status" aria-live="polite">
        {briefingSaid}
      </span>
      <Toasts
        error={error}
        setError={setError}
        notice={notice}
        noticeInInspector={noticeInInspector}
        setNotice={setNotice}
      />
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
        <CommandPalette
          setPalette={setPalette}
          matching={matching}
          paletteIndex={paletteIndex}
          setPaletteIndex={setPaletteIndex}
          query={query}
          setQuery={setQuery}
          openOperation={(command, values) =>
            command.id.startsWith("view:") || command.id.startsWith("voice:")
              ? runView(command.id)
              : openOperation(command, values)
          }
          selected={selected}
          destination={destination}
          permitted={permitted}
          paletteCli={paletteCli}
          setPaletteCli={setPaletteCli}
          cliCommands={cliCommands}
          hostApi={hostApi}
          setCliCommands={setCliCommands}
          fail={fail}
        />
      )}
      {operation && (
        <OperationDialog
          operation={operation}
          values={values}
          setValues={setValues}
          view={view}
          info={info}
          permitted={permitted}
          modelCatalog={modelCatalog}
          pickerLists={pickerLists}
          orchestrator={orchestrator}
          fixedThread={fixedThread}
          connected={connected}
          operationBusy={operationBusy}
          setOperation={setOperation}
          operationError={operationError}
          execute={execute}
          moreOpen={moreOpen}
          setMoreOpen={setMoreOpen}
          result={result}
          rpc={rpc}
          fail={fail}
          setDestination={setDestination}
          setSelected={setSelected}
          setSection={setSection}
          hostApi={hostApi}
          workspace={workspace}
        />
      )}
      {confirmation && (
        <ConfirmationDialog
          confirmation={confirmation}
          setConfirmation={setConfirmation}
        />
      )}
      {landRefused && (
        <LandRefusedDialog
          refused={landRefused}
          onClose={() => setLandRefused(undefined)}
          onSend={({ thread, why }) => {
            restoreDraft(workspace + ":" + thread, why, true);
            // The others stay to be sent; the last one opens its thread's message box.
            const rest = landRefused.filter((r) => r.thread !== thread);
            setLandRefused(rest.length ? rest : undefined);
            if (!rest.length) openFull(thread);
          }}
        />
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
        <WorkspacesDialog
          setWorkspaceModal={setWorkspaceModal}
          workspaces={workspaces}
          workspace={workspace}
          connect={connect}
          cliAction={cliAction}
          hostApi={hostApi}
          newWorkspace={newWorkspace}
          setNewWorkspace={setNewWorkspace}
          fail={fail}
        />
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

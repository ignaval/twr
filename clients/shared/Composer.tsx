// The message box under a conversation: the text, its `/` command and `@` thread
// suggestions, the reply suggestion, uploads and the send button, and the voice dock's places
// (VoiceDock.tsx renders into them: its state under the buttons, its tools beside Upload,
// push to talk beside Send). It owns the text
// as you type: the drafts live in a store outside React state (`Drafts`), and only this
// component subscribes to the one on screen, so a keystroke re-renders the box, not the
// whole app. App reads the drafts when it acts on them (sending, slash commands) and
// writes them when something else fills the box (take back, the outbox). Attached files
// show inside the box (ComposerAttachments) and join the text only as it is sent.
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { ArrowUp, ChevronDown, Paperclip, RotateCw } from "lucide-react";
import {
  isCommandDraft,
  isShellDraft,
  isSlashDraft,
  type OfflineJournal,
} from "./offline";
import { unfinished, type UploadController } from "./uploads";
import { ComposerAttachments, attachmentWait } from "./ComposerAttachments";
import { takesSuggestion, type useAssistance } from "./assistance";
import { Spinner } from "./ui";
import { SendAsLoop, useLoops } from "./LoopViews";
import { startAccess } from "./loops";
import { announce } from "./a11y";
import type { DesktopAPI, Thread } from "./types";

/**
 * Makes the message field as tall as its text, wrapped lines included: at least its CSS
 * `min-height` (its `rows`), at most its CSS `max-height`, past which the text scrolls
 * inside it. The composer's own box keeps its height while the field is measured, so the
 * conversation above it does not move (one scrolled to its end stays there).
 *
 * Nor does it grow past the bottom of what clips the composer (the window's content
 * column): when the window has less room than the cap allows for (a short window, the
 * largest text size, a notice above the conversation), it stops where the composer's
 * buttons are still in view, and the text scrolls inside it.
 */
export function fitToText(field: HTMLTextAreaElement | null) {
  if (!field?.isConnected) return;
  const box = field.parentElement;
  const held = box?.style.height ?? "";
  if (box) box.style.height = `${box.getBoundingClientRect().height}px`;
  field.style.height = "";
  // The field's borders (box-sizing: border-box) on top of its text and padding.
  const needed = field.scrollHeight + field.offsetHeight - field.clientHeight;
  if (needed > field.offsetHeight)
    field.style.height = `${Math.ceil(needed)}px`;
  if (box) box.style.height = held;
  const view = field.ownerDocument?.defaultView;
  if (!box || !field.style.height || !view) return;
  let clip = box.parentElement;
  while (clip && !/clip|hidden/.test(view.getComputedStyle(clip).overflowY))
    clip = clip.parentElement;
  if (!clip) return;
  const over =
    box.getBoundingClientRect().bottom +
    (parseFloat(view.getComputedStyle(box).marginBottom) || 0) -
    clip.getBoundingClientRect().bottom;
  if (over > 0.5)
    field.style.height = `${Math.max(0, Math.floor(field.offsetHeight - over))}px`;
}

/**
 * The message drafts, one per destination: `<workspace>:orchestrator` or
 * `<workspace>:<thread id>`. Every change replaces the record (what `all()` returned is
 * never changed afterwards) and then calls the subscribers.
 */
export class Drafts {
  private values: Record<string, string> = {};
  private speech: Record<string, boolean> = {};
  /** Dictation remains spoken until explicitly reviewed, even after edits or reload. */
  isSpoken(key: string) {
    return Boolean(this.get(key) && this.speech[key]);
  }
  spoken() {
    return { ...this.speech };
  }
  restoreSpoken(saved: Record<string, boolean> = {}) {
    this.speech = { ...saved, ...this.speech };
  }
  dictate(key: string, text: string) {
    this.speech[key] = true;
    this.set(key, (old) =>
      old ? old + (/\s$/.test(old) ? "" : " ") + text : text,
    );
  }
  review(key: string, text: string) {
    // A review only covers the exact text shown. New speech still needs review.
    if (this.get(key) === text) {
      delete this.speech[key];
      for (const listener of [...this.listeners]) listener();
    }
  }
  private listeners = new Set<() => void>();
  /** The draft for one destination, `""` when there is none. */
  get(key: string): string {
    return this.values[key] || "";
  }
  /** Every destination's draft. */
  all(): Record<string, string> {
    return this.values;
  }
  /** Sets one destination's draft, or changes it from what it was. */
  set(
    key: string,
    value: string | ((old: string | undefined) => string | undefined),
  ) {
    this.update(
      (old) =>
        ({
          ...old,
          [key]: typeof value === "function" ? value(old[key]) : value,
        }) as Record<string, string>,
    );
  }
  /** Replaces the whole record, from what it was. */
  update(change: (old: Record<string, string>) => Record<string, string>) {
    this.values = change(this.values);
    this.speech = Object.fromEntries(
      Object.entries(this.speech).filter(([key]) => this.values[key]),
    );
    for (const listener of [...this.listeners]) listener();
  }
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };
}

/**
 * Whether Enter in a message field sends: alone, on a computer, never while an input method
 * composes (its Enter ends the composition; Safari says so only by `keyCode` 229). On a phone
 * Enter is a new line and the Send button sends.
 */
export function sendsOnEnter(event: {
  key: string;
  shiftKey: boolean;
  keyCode?: number;
  nativeEvent?: { isComposing?: boolean };
}) {
  return (
    event.key === "Enter" &&
    !event.shiftKey &&
    !event.nativeEvent?.isComposing &&
    event.keyCode !== 229 &&
    document.documentElement.dataset.mobile !== "true"
  );
}

/** One destination's draft, re-rendering the caller when it changes. */
export function useDraft(drafts: Drafts, key: string) {
  const read = () => drafts.get(key);
  return useSyncExternalStore(drafts.subscribe, read, read);
}

/** Whether a destination has a draft: re-renders the caller only when that changes. */
export function useHasDraft(drafts: Drafts, key: string) {
  const read = () => !!drafts.get(key);
  return useSyncExternalStore(drafts.subscribe, read, read);
}

/** Where the voice dock (VoiceDock.tsx) puts itself in the message box: its state, notices
 * and live region (a row of the box), its tools (in the header, after Upload) and push to
 * talk (beside Send). */
export interface ComposerVoiceSlots {
  top: HTMLElement;
  /** In the box's top line, between the destination and its status: the state row, which
   * takes that line's free room instead of growing the box. */
  status: HTMLElement;
  tools: HTMLElement;
  talk: HTMLElement;
}

/** Which suggestion list is dismissed or chosen in, kept while the box is unmounted
 * (another section is on screen), as it was when App held it. */
export interface ComposerMemory {
  slashHidden: boolean;
  slashIndex: number;
  mentionHidden: boolean;
  mentionIndex: number;
}
export const composerMemory = (): ComposerMemory => ({
  slashHidden: false,
  slashIndex: -1,
  mentionHidden: false,
  mentionIndex: 0,
});

export function Composer({
  drafts,
  draftKey,
  memory,
  input,
  hostApi,
  operate,
  connected,
  journal,
  sending,
  workspace,
  target,
  destination,
  setDestination,
  orchestrator,
  workers,
  slashCommands,
  shellCwd,
  assistance,
  acceptSuggestion,
  onEdit,
  send,
  submitSlash,
  sendAsLoop,
  uploads,
  onDismissKeyboard,
  fail,
  modelPicker,
  onVoiceSlots,
}: {
  drafts: Drafts;
  /** The destination on screen: its draft is the box's text. */
  draftKey: string;
  memory: ComposerMemory;
  input: RefObject<HTMLTextAreaElement | null>;
  hostApi: DesktopAPI;
  /** This device may send messages (its `operate` scope). */
  operate: boolean;
  connected: boolean;
  journal?: OfflineJournal;
  sending: boolean;
  workspace: string;
  target?: Thread;
  destination?: string;
  setDestination: (thread: string | undefined) => void;
  orchestrator?: Thread;
  /** The threads `@` can reference. */
  workers: Thread[];
  /** The commands `/` suggests. */
  slashCommands: { id: string; title: string }[];
  shellCwd?: string;
  assistance: ReturnType<typeof useAssistance>;
  acceptSuggestion: () => void;
  /** Called on every change typed in the box (it forgets an accepted suggestion). */
  onEdit: () => void;
  send: (event?: FormEvent) => Promise<void>;
  submitSlash: (text: string) => Promise<void>;
  /** Send as implementation loop: the composer's draft is the task. Only while the
   * destination is a thread. `started` is called once the hub took the loop. */
  sendAsLoop?: (started: () => void) => void;
  uploads: UploadController;
  onDismissKeyboard?: () => void;
  fail: (error: unknown) => void;
  /** The model and effort picker (`ModelPicker`), at the footer row's right. */
  modelPicker?: ReactNode;
  /** The voice dock's places in the box, handed over once they are mounted (and `undefined`
   * as they go): without it the box has none. */
  onVoiceSlots?: (slots: ComposerVoiceSlots | undefined) => void;
}) {
  const draft = useDraft(drafts, draftKey);
  const voiceTop = useRef<HTMLDivElement>(null);
  const voiceStatus = useRef<HTMLDivElement>(null);
  const voiceTools = useRef<HTMLDivElement>(null);
  const voiceTalk = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    if (!onVoiceSlots) return;
    const [top, status, tools, talk] = [
      voiceTop.current,
      voiceStatus.current,
      voiceTools.current,
      voiceTalk.current,
    ];
    if (!top || !status || !tools || !talk) return;
    onVoiceSlots({ top, status, tools, talk });
    return () => onVoiceSlots(undefined);
  }, [onVoiceSlots]);
  // The conversation's attached files: a message carries the uploaded ones (not a
  // command or a shell line), and waits while any is still on its way. They are keyed as
  // the draft is: the orchestrator's stay with it when its thread changes.
  const conversation = destination || "orchestrator";
  const attached = useSyncExternalStore(
    uploads.subscribe,
    uploads.getSnapshot,
  ).filter(
    (item) =>
      !!target &&
      item.conversation === conversation &&
      item.workspace === workspace,
  );
  const counts = useMemo(() => {
    const names = new Map<string, number>();
    for (const { name } of workers) names.set(name, (names.get(name) ?? 0) + 1);
    return names;
  }, [workers]);
  const draftHint = (id: string) =>
    id !== conversation && drafts.get(workspace + ":" + id) ? " · draft" : "";
  const carriesFiles = !isCommandDraft(draft);
  const filesWait = carriesFiles && attached.some(unfinished);
  const filesReady =
    carriesFiles && attached.some((item) => item.phase === "ready");
  const spokenDraft = useSyncExternalStore(drafts.subscribe, () =>
    drafts.isSpoken(draftKey),
  );
  const [slashHidden, setSlashHidden] = useState(memory.slashHidden);
  const [mentionIndex, setMentionIndex] = useState(memory.mentionIndex);
  const [mentionHidden, setMentionHidden] = useState(memory.mentionHidden);
  const [slashIndex, setSlashIndex] = useState(memory.slashIndex);
  // Run as loop: Send starts an implementation loop with the message as its task. It
  // goes with the conversation it was turned on in, and turns off once the loop started
  // (or you turn it off). Losing the connection leaves it on: Send then waits, so the
  // task never goes out, or to the outbox, as an ordinary message.
  const [asLoop, setAsLoop] = useState(false);
  useEffect(() => setAsLoop(false), [draftKey]);
  const loops = useLoops();
  const loopOn = asLoop && !!sendAsLoop && !!target && !target.is_orchestrator;
  const loopAccess = startAccess(loops.access, target);
  const loopWhy = !loopAccess.act
    ? loopAccess.why || "A loop can't start now."
    : !connected
      ? "Loop actions need a live connection."
      : "";
  const submit = (event?: FormEvent) => {
    if (loopOn) {
      event?.preventDefault();
      if (loopWhy) {
        announce(
          `${loopWhy} Turn off Run as loop to send it as a message.`,
          "assertive",
        );
        return;
      }
      sendAsLoop(() => setAsLoop(false));
      return;
    }
    void send(event);
  };
  // The field grows and shrinks with its text (fitToText): on every change of the text
  // (typing, sending, a draft put back), of its width (a resized window, a rotated phone)
  // and of the text size.
  useLayoutEffect(() => fitToText(input.current), [draft, input]);
  useEffect(() => {
    const field = input.current;
    if (!field || typeof ResizeObserver === "undefined") return;
    let width = field.clientWidth;
    const refit = () => fitToText(field);
    const resized = new ResizeObserver(() => {
      if (field.clientWidth === width) return;
      width = field.clientWidth;
      refit();
    });
    resized.observe(field);
    window.addEventListener("twr:typography", refit);
    // A window made shorter leaves the field less room.
    window.addEventListener("resize", refit);
    return () => {
      resized.disconnect();
      window.removeEventListener("twr:typography", refit);
      window.removeEventListener("resize", refit);
    };
  }, [input]);
  useEffect(() => {
    Object.assign(memory, {
      slashHidden,
      slashIndex,
      mentionHidden,
      mentionIndex,
    });
  }, [memory, slashHidden, slashIndex, mentionHidden, mentionIndex]);
  function chooseMention(thread: Thread) {
    drafts.set(draftKey, draft.replace(/@[\w-]*$/, "@" + thread.name + " "));
    setMentionHidden(true);
    input.current?.focus();
  }
  const mentions = draft.match(/(?:^|\s)@([\w-]*)$/)
    ? workers
        .filter((t) => t.name.startsWith(draft.match(/@([\w-]*)$/)?.[1] || ""))
        .slice(0, 6)
    : [];
  const slashMatches = isSlashDraft(draft)
    ? slashCommands
        .filter((c) => c.id.startsWith(draft.slice(1).split(/\s/)[0]))
        .slice(0, 6)
    : [];
  return (
    <>
      {!draft &&
        assistance.suggestion &&
        document.documentElement.dataset.mobile === "true" && (
          <button className="suggested-message" onClick={acceptSuggestion}>
            <span className="visually-hidden">Suggested reply: </span>
            <span>{assistance.suggestion}</span>
            <span className="visually-hidden">, tap to use</span>
          </button>
        )}
      <form
        className={`composer ${isShellDraft(draft) ? "shell-mode" : ""}`}
        aria-label="Message composer"
        onSubmit={submit}
      >
        <div className="composer-label">
          <span className="destination-chip">
            <span className="destination-dot" aria-hidden="true" />
            To:{" "}
            {isShellDraft(draft) ? (
              <b>
                Shell ·{" "}
                {destination ? target?.name : shellCwd || "workspace folder"}
                {draft.startsWith("!!") ? " · share result" : ""}
              </b>
            ) : (
              <select
                aria-label="Message recipient"
                value={destination || ""}
                disabled={sending}
                onChange={(e) => setDestination(e.target.value || undefined)}
              >
                <option value="">
                  Orchestrator{draftHint("orchestrator")}
                </option>
                {destination && !workers.some((w) => w.id === destination) && (
                  <option value={destination} disabled>
                    {target?.name || destination}
                  </option>
                )}
                {workers.map((worker) => (
                  <option key={worker.id} value={worker.id}>
                    {worker.name}
                    {(counts.get(worker.name) ?? 0) > 1
                      ? " · " + worker.id
                      : ""}
                    {draftHint(worker.id)}
                  </option>
                ))}
              </select>
            )}
          </span>
          {onVoiceSlots && (
            <div className="composer-voice-status" ref={voiceStatus} />
          )}
          <div className="composer-utilities">
            {hostApi.uploadFile && operate && (
              <label
                className="attachment-button"
                title="Upload files to this thread"
              >
                <Paperclip size={18} />
                <span className="sr-only">Upload files</span>
                <input
                  type="file"
                  aria-label="Upload files"
                  multiple
                  disabled={!connected || !target || sending}
                  onChange={(event) => {
                    const files = Array.from(event.target.files || []);
                    event.target.value = "";
                    if (target) {
                      try {
                        uploads.add(files, target.id, workspace, conversation);
                      } catch (error) {
                        fail(error);
                      }
                    }
                  }}
                />
              </label>
            )}
            {onVoiceSlots && (
              <div className="composer-voice-tools" ref={voiceTools} />
            )}
            <span className="composer-state">
              {!connected
                ? "Disconnected"
                : target
                  ? target.status_label || target.status
                  : "Choose an orchestrator"}
            </span>
            {onDismissKeyboard && (
              <button
                type="button"
                className="keyboard-dismiss"
                aria-label="Dismiss keyboard"
                onClick={onDismissKeyboard}
              >
                <ChevronDown size={18} />
              </button>
            )}
          </div>
        </div>
        <ComposerAttachments
          controller={uploads}
          conversation={target ? conversation : undefined}
          workspace={workspace}
        />
        <textarea
          ref={input}
          aria-label={
            destination
              ? `Message ${target?.name} directly`
              : "Message orchestrator"
          }
          aria-describedby="twr-composer-hints"
          aria-autocomplete={
            mentions.length || slashMatches.length ? "list" : undefined
          }
          aria-controls={
            mentions.length && !mentionHidden
              ? "twr-mentions"
              : slashMatches.length && !slashHidden
                ? "twr-slash-suggestions"
                : undefined
          }
          aria-activedescendant={
            mentions.length && !mentionHidden
              ? `twr-mention-${mentionIndex % mentions.length}`
              : slashMatches.length && !slashHidden && slashIndex >= 0
                ? `twr-slash-${slashIndex % slashMatches.length}`
                : undefined
          }
          value={draft}
          onChange={(e) => {
            onEdit();
            drafts.set(draftKey, e.target.value);
            setSlashHidden(false);
            setSlashIndex(-1);
            setMentionHidden(false);
            setMentionIndex(0);
          }}
          placeholder={
            // A suggestion shows as the empty box's placeholder, as the TUI's
            // ghost text: Tab or → takes it, typing types over it.
            !draft && assistance.suggestion
              ? assistance.suggestion
              : document.documentElement.dataset.mobile === "true"
                ? "Message…"
                : destination
                  ? `Message ${target?.name} directly…`
                  : "Ask your orchestrator to build something…"
          }
          // The empty field's height; fitToText grows it with the text.
          rows={1}
          disabled={(!connected && !journal) || !operate}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (
              takesSuggestion(
                e,
                draft,
                assistance.suggestion,
                assistance.suggestionShownFor(),
              )
            ) {
              e.preventDefault();
              acceptSuggestion();
              return;
            }
            if (mentions.length && !mentionHidden) {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                setMentionIndex(
                  (i) =>
                    (i + (e.key === "ArrowDown" ? 1 : mentions.length - 1)) %
                    mentions.length,
                );
                return;
              }
              if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
                e.preventDefault();
                chooseMention(mentions[mentionIndex % mentions.length]);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                setMentionHidden(true);
                return;
              }
            }
            if (e.key === "Escape" && slashMatches.length && !slashHidden) {
              e.preventDefault();
              e.stopPropagation();
              setSlashHidden(true);
              setSlashIndex(-1);
              return;
            }
            if (
              slashMatches.length &&
              !slashHidden &&
              !draft.includes("\n") &&
              (e.key === "ArrowDown" || e.key === "ArrowUp")
            ) {
              // Arrow keys pick a suggested command; Enter then runs it.
              e.preventDefault();
              setSlashIndex((i) =>
                e.key === "ArrowDown"
                  ? (i + 1) % slashMatches.length
                  : i <= 0
                    ? slashMatches.length - 1
                    : i - 1,
              );
              return;
            }
            if (
              e.key === "Enter" &&
              !e.shiftKey &&
              slashMatches.length &&
              !slashHidden &&
              slashIndex >= 0
            ) {
              e.preventDefault();
              const command = slashMatches[slashIndex % slashMatches.length];
              setSlashIndex(-1);
              void submitSlash(
                "/" + command.id + draft.slice(1).replace(/^\S+/, ""),
              );
              return;
            }
            if (sendsOnEnter(e)) {
              e.preventDefault();
              submit();
            }
          }}
        />
        <div className="composer-bottom">
          {/* The hints show while the box is empty (they describe what typing can do), and
              once it starts with `!`, what the shell prefixes do. */}
          <span id="twr-composer-hints">
            {draft.startsWith("!") ? (
              <>
                <kbd>!</kbd> runs a shell command <span>·</span> <kbd>!!</kbd>{" "}
                also shares its output <span>·</span> <kbd>!!!</kbd> sends it as
                a message
              </>
            ) : !draft ? (
              <>
                <kbd>/</kbd> commands <span>·</span> <kbd>@</kbd> reference a
                thread <span>·</span> Shift Enter for a new line
                {assistance.suggestion && (
                  <span>
                    {" "}
                    · <kbd>Tab</kbd> or <kbd>→</kbd> takes the suggestion
                  </span>
                )}
              </>
            ) : null}
          </span>
          {/* Where a request on a phone takes the rows above (mobile.css): who the message
              goes to, and that files go with it. */}
          <span className="composer-compact">
            To{" "}
            <b>
              {isShellDraft(draft)
                ? "Shell"
                : destination
                  ? target?.name || destination
                  : "Orchestrator"}
            </b>
            {attached.length > 0 &&
              ` · ${attached.length} ${attached.length === 1 ? "file" : "files"}`}
          </span>
          {modelPicker}
          <div className="composer-actions">
            {sendAsLoop && target && !target.is_orchestrator && (
              <SendAsLoop
                thread={target}
                phone={document.documentElement.dataset.mobile === "true"}
                busy={sending}
                on={asLoop}
                onChange={setAsLoop}
              />
            )}
            {onVoiceSlots && <span className="composer-talk" ref={voiceTalk} />}
            <button
              className={`send-button ${loopOn ? "as-loop" : ""}`}
              type="submit"
              disabled={
                loopOn
                  ? !operate || !!loopWhy || filesWait || sending
                  : !operate ||
                    (!draft.trim() && !filesReady) ||
                    filesWait ||
                    (!connected &&
                      (spokenDraft || !journal || isCommandDraft(draft))) ||
                    (!target && !isSlashDraft(draft)) ||
                    sending
              }
              aria-label={
                loopOn
                  ? "Start implementation loop"
                  : connected
                    ? "Send message"
                    : "Save message for later"
              }
              aria-describedby={filesWait ? "twr-attachment-wait" : undefined}
              title={
                filesWait
                  ? attachmentWait(attached)
                  : loopOn
                    ? loopWhy
                      ? `${loopWhy} Turn off Run as loop to send it as a message.`
                      : "Start an implementation loop with this message as its task"
                    : !connected && spokenDraft
                      ? "Reconnect to send dictated text"
                      : connected
                        ? "Send message"
                        : "Save on this device until the hub reconnects"
              }
            >
              {sending ? (
                <Spinner />
              ) : loopOn ? (
                <RotateCw size={18} />
              ) : (
                <ArrowUp size={18} />
              )}
            </button>
          </div>
        </div>
        {onVoiceSlots && <div className="composer-voice" ref={voiceTop} />}
        {mentions.length > 0 && !mentionHidden && (
          <div
            className="mentions"
            id="twr-mentions"
            role="listbox"
            aria-label="Threads to reference"
          >
            {mentions.map((t, i) => (
              <button
                className={i === mentionIndex % mentions.length ? "active" : ""}
                type="button"
                role="option"
                id={`twr-mention-${i}`}
                aria-selected={i === mentionIndex % mentions.length}
                tabIndex={-1}
                key={t.id}
                onClick={() => chooseMention(t)}
              >
                {" "}
                @{t.name}
              </button>
            ))}
          </div>
        )}
        {slashMatches.length > 0 && !slashHidden && (
          <div
            className="mentions slash-suggestions"
            id="twr-slash-suggestions"
            role="listbox"
            aria-label="Commands"
          >
            {slashMatches.map((command, i) => (
              <button
                type="button"
                role="option"
                id={`twr-slash-${i}`}
                className={
                  slashIndex >= 0 && i === slashIndex % slashMatches.length
                    ? "active"
                    : ""
                }
                aria-selected={
                  slashIndex >= 0 && i === slashIndex % slashMatches.length
                }
                tabIndex={-1}
                key={command.id}
                onClick={() =>
                  submitSlash(
                    "/" + command.id + draft.slice(1).replace(/^\S+/, ""),
                  )
                }
              >
                <b>/{command.id}</b>
                <span className="visually-hidden">, </span>
                <span>{command.title}</span>
              </button>
            ))}
          </div>
        )}
      </form>
    </>
  );
}

import type { RefObject } from "react";
import {
  Check,
  GitBranch,
  MessageSquare,
  TerminalSquare,
  X,
} from "lucide-react";
import type { MenuItem } from "./ActionsMenu";
import type { Act, HostApi, Permitted, Rpc, Setter } from "./appHelpers";
import { AttentionCard } from "./AttentionViews";
import { PaneResize } from "./LayoutOptions";
import { LoopsSection } from "./LoopViews";
import type { Section } from "./Managers";
import { openModelPicker } from "./ModelPicker";
import { gitWords, statusIcon } from "./threadStatus";
import { PermissionModePicker, ThreadActions } from "./ThreadActions";
import { threadStyle } from "./threadColor";
import type { Attention, DesktopAPI, Thread } from "./types";
import { DataView, Markdown } from "./ui";

/** A thread's details (`#twr-inspector`): talk to it, its terminal, its actions, model,
 * mode and worktree, its requests and loops, and its latest report. */
export function Inspector({
  selectedThread,
  setSelected,
  selected,
  destination,
  section,
  detailsToggle,
  notice,
  error,
  noticeInInspector,
  setNotice,
  setDestination,
  setSection,
  openTerminal,
  has,
  pins,
  togglePin,
  action,
  threadMenu,
  target,
  permitted,
  connected,
  rpc,
  fail,
  hostApi,
  attentionFor,
  respond,
  dismissAttention,
  loopFocus,
  setLoopFocus,
}: {
  selectedThread: Thread;
  setSelected: Setter<string | undefined>;
  selected?: string;
  destination?: string;
  section: Section;
  detailsToggle: RefObject<HTMLButtonElement | null>;
  notice: string;
  error: string;
  noticeInInspector: boolean;
  setNotice: Setter<string>;
  setDestination: Setter<string | undefined>;
  setSection: Setter<Section>;
  openTerminal: (
    request: Parameters<DesktopAPI["terminalOpen"]>[0],
  ) => Promise<unknown>;
  has: (id: string) => boolean;
  pins: string[];
  togglePin: (id: string) => void;
  action: Act;
  threadMenu: (thread: string, hints?: boolean) => MenuItem[];
  target?: Thread;
  permitted: Permitted;
  connected: boolean;
  rpc: Rpc;
  fail: (e: unknown) => void;
  hostApi: HostApi;
  attentionFor: (id: string) => Attention[];
  respond: (item: Attention, answer: string, message?: string) => Promise<void>;
  dismissAttention: (item: Attention) => Promise<void>;
  loopFocus?: string;
  setLoopFocus: Setter<string | undefined>;
}) {
  return (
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
        <h2 className="thread-ink" style={threadStyle(selectedThread.accent)}>
          {selectedThread.name}
        </h2>
        <div className={`thread-status status-${selectedThread.status}`}>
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
              {selectedThread.model_actual || selectedThread.model || "Default"}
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
                .reveal(selectedThread.worktree || selectedThread.repo || "")
                .catch(fail)
            }
          >
            {selectedThread.worktree || selectedThread.repo || "—"}
          </button>
          {gitWords(selectedThread) && (
            <>
              <span>Branch</span>
              <b className="inspector-git">
                <GitBranch size={12} aria-hidden="true" />
                {gitWords(selectedThread)}
              </b>
            </>
          )}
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
  );
}

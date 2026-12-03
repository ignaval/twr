import type { RefObject } from "react";
import {
  Bell,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Filter,
  LayoutGrid,
  MessageSquare,
  PanelLeftClose,
  Plus,
  Search,
  Settings2,
} from "lucide-react";
import type { Act, Permitted, Setter, nav } from "./appHelpers";
import { PaneResize } from "./LayoutOptions";
import { offersReview } from "./loops";
import { navSection, type Section } from "./Managers";
import { ThreadCard } from "./ThreadCard";
import { threadStyle } from "./threadColor";
import type { Attention, Thread, ViewState } from "./types";
import type { WorkspaceEntry } from "./workspaceTree";

/** The sidebar: Needs you and the grid, every workspace's threads, Manage, Commands and
 * Settings. On a narrow window it is the More sheet, over the app (`sidebarModal`), with
 * its backdrop. */
export function Sidebar({
  sidebar,
  setSidebar,
  sidebarRef,
  sidebarModal,
  section,
  setSection,
  view,
  workers,
  visible,
  focus,
  setFocus,
  parked,
  setParked,
  entries,
  collapsed,
  toggleCollapsed,
  destination,
  permitted,
  openIn,
  actionRef,
  connecting,
  connected,
  attentionFor,
  selected,
  pins,
  selectThread,
  openThread,
  showLoop,
  offerReview,
  setWorkspaceModal,
  visibleNav,
  setQuery,
  setPalette,
  version,
  setHovering,
}: {
  sidebar: boolean;
  setSidebar: Setter<boolean>;
  sidebarRef: RefObject<HTMLElement | null>;
  sidebarModal: boolean;
  section: Section;
  setSection: Setter<Section>;
  view: ViewState;
  workers: Thread[];
  visible: Thread[];
  focus: boolean;
  setFocus: Setter<boolean>;
  parked: boolean;
  setParked: Setter<boolean>;
  entries: WorkspaceEntry[];
  collapsed: string[];
  toggleCollapsed: (name: string) => void;
  destination?: string;
  permitted: Permitted;
  openIn: (
    name: string,
    thread?: string,
    talk?: boolean,
    then?: () => void,
  ) => void;
  actionRef: RefObject<Act>;
  connecting: boolean;
  connected: boolean;
  attentionFor: (id: string) => Attention[];
  selected?: string;
  pins: string[];
  selectThread: (id: string) => void;
  openThread: (id: string) => void;
  showLoop: (id: string) => void;
  offerReview: boolean;
  setWorkspaceModal: Setter<boolean>;
  visibleNav: typeof nav;
  setQuery: Setter<string>;
  setPalette: Setter<boolean>;
  version?: string;
  setHovering: Setter<boolean>;
}) {
  return (
    <>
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
            <span>v{version || "0.7.0"}</span>
          </div>
        </div>
      </aside>
    </>
  );
}

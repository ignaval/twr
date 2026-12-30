import type { ReactNode, RefObject } from "react";
import {
  AlertCircle,
  ArrowLeft,
  Bell,
  ChevronDown,
  Menu,
  MoreHorizontal,
  PanelRightClose,
  PanelRightOpen,
  Settings2,
} from "lucide-react";
import { ActionsMenu, type MenuItem } from "./ActionsMenu";
import {
  sectionTitle,
  type HostApi,
  type Rpc,
  type Setter,
} from "./appHelpers";
import type { Section } from "./Managers";
import { threadStyle } from "./threadColor";
import type { Thread } from "./types";
import { UsageButton } from "./UsageLimits";
import type { WorkspaceEntry } from "./workspaceTree";

const mac = () =>
  ["darwin", "ios"].includes(document.documentElement.dataset.platform || "");

/** A workspace's state in words, as its sidebar entry says it. */
export function workspaceStatus(entry: WorkspaceEntry) {
  if (entry.running === false) return "hub not running";
  return (
    [
      entry.waiting ? `${entry.waiting} waiting on you` : "",
      entry.working ? `${entry.working} working` : "",
    ]
      .filter(Boolean)
      .join(", ") || (entry.stale ? "not refreshed" : "idle")
  );
}

/**
 * The app's one header: the sidebar drawer's button, the workspace (a menu that switches
 * it, with what waits on you in every workspace, and beside it a way to Needs you while
 * requests wait in other workspaces or hubs), who the conversation is with, read aloud
 * and usage, the command palette and the actions menu (`menu`: the conversation's actions,
 * New thread, Needs you, search, the thread grid and the shell). A worker's conversation,
 * opened in full, tints the header in the thread's colour and offers the way back (Esc); so
 * does any other page, named by where it goes back to.
 *
 * On a phone (`phone`) it is one row: the place, "<hub> · <workspace> ▾" (the hub's button,
 * then the workspace menu), what waits on you as a badge that opens Needs you, and ⋯, which
 * opens the sidebar as a sheet with the menu's actions at its top. The title is for screen
 * readers there, the usage gauge is the sheet's Usage limits, and the drawer has no ≡.
 */
export function AppHeader({
  sidebar,
  setSidebar,
  section,
  setSection,
  destination,
  setDestination,
  target,
  workspace,
  entries,
  openWorkspace,
  manageWorkspaces,
  connected,
  headerAccessory,
  speaking,
  hostApi,
  rpc,
  usageRevision,
  detailsToggle,
  selected,
  setSelected,
  menu,
  openPalette,
  otherHubsWaiting = 0,
  needsYou = false,
  openNeedsYou,
  closeNeedsYou,
  phone = false,
}: {
  sidebar: boolean;
  setSidebar: Setter<boolean>;
  section: Section;
  setSection: Setter<Section>;
  destination?: string;
  setDestination: Setter<string | undefined>;
  /** The conversation's thread: the orchestrator, or the worker opened in full. */
  target?: Thread;
  workspace: string;
  entries: WorkspaceEntry[];
  openWorkspace: (id: string) => void;
  manageWorkspaces: () => void;
  connected: boolean;
  headerAccessory?: ReactNode;
  /** Quiet while this device reads aloud off the chat: on a phone it sits with the actions,
   * apart from the hub and workspace pill. */
  speaking?: ReactNode;
  hostApi: HostApi;
  rpc: Rpc;
  usageRevision: string;
  detailsToggle: RefObject<HTMLButtonElement | null>;
  selected?: string;
  setSelected: Setter<string | undefined>;
  menu: MenuItem[];
  openPalette: () => void;
  /** Requests waiting on other hubs (Needs you lists them with this one's workspaces). */
  otherHubsWaiting?: number;
  /** Needs you is open. */
  needsYou?: boolean;
  openNeedsYou?: () => void;
  closeNeedsYou?: () => void;
  /** Laid out for a phone (App's `usePhone`). */
  phone?: boolean;
}) {
  const current = entries.find((entry) => entry.current);
  const name = current?.name || workspace;
  const here = current?.waiting || 0;
  const elsewhere = entries
    .filter((entry) => !entry.current && entry.running !== false)
    .reduce((sum, entry) => sum + entry.waiting, 0);
  const waiting = here + elsewhere;
  // Outside this workspace: what the dock, which shows this one's, never gets to.
  const away = elsewhere + otherHubsWaiting;
  const where =
    elsewhere && otherHubsWaiting
      ? "other workspaces and hubs"
      : otherHubsWaiting
        ? "other hubs"
        : "other workspaces";
  const diving = section === "chat" && !!destination && !!target;
  const shown = diving && selected === target?.id;
  // Where the way back goes: from a page, the conversation it was opened over (a worker's
  // when one was open); from a worker's conversation, the orchestrator.
  const backTo =
    section !== "chat" && destination && target && !target.is_orchestrator
      ? target.name
      : undefined;
  const back = () => {
    if (section !== "chat") setSection("chat");
    else setDestination(undefined);
  };
  const model = target
    ? target.model_actual || target.model || "default model"
    : undefined;
  return (
    <header
      className={`topbar drag-region ${diving ? "diving" : ""}`}
      style={diving ? threadStyle(target?.accent) : undefined}
    >
      <div className="topbar-left">
        <button
          className="icon-button topbar-drawer"
          aria-label="Show sidebar"
          aria-controls="twr-sidebar"
          aria-expanded={sidebar}
          aria-haspopup="dialog"
          aria-keyshortcuts={mac() ? "Meta+B" : "Control+B"}
          title={`Workspaces and threads (${mac() ? "⌘B" : "Ctrl B"})`}
          onClick={() => setSidebar(true)}
        >
          <Menu size={18} aria-hidden="true" />
        </button>
        {phone && headerAccessory && (
          <div className="topbar-accessory topbar-hub">{headerAccessory}</div>
        )}
        <ActionsMenu
          className="workspace-menu"
          label={`Workspace ${name}${here ? `, ${here} waiting on you` : ""}${elsewhere ? `, ${elsewhere} waiting in other workspaces` : ""}: switch workspace`}
          summary={
            <>
              <span className="workspace-menu-name">{name}</span>
              {waiting > 0 && (
                <span
                  className="workspace-menu-count"
                  title={`${waiting} waiting on you`}
                >
                  <AlertCircle size={12} aria-hidden="true" />
                  {waiting}
                </span>
              )}
              <ChevronDown size={13} aria-hidden="true" />
            </>
          }
          items={[
            ...entries.map((entry) => ({
              key: "workspace:" + entry.id,
              label: entry.name,
              hint: workspaceStatus(entry),
              current: entry.current,
              onSelect: () => openWorkspace(entry.id),
            })),
            {
              key: "manage-workspaces",
              label: "Workspaces…",
              icon: <Settings2 size={16} aria-hidden="true" />,
              dialog: true,
              group: true,
              onSelect: manageWorkspaces,
            },
          ]}
        />
        {!phone && away > 0 && !needsYou && openNeedsYou && (
          <button
            type="button"
            className="topbar-needs-you"
            aria-label={`Needs you: ${away} waiting in ${where}`}
            title={`${away} waiting in ${where}: open Needs you`}
            onClick={openNeedsYou}
          >
            <Bell size={13} aria-hidden="true" />
            {away}
          </button>
        )}
        {section !== "chat" || diving ? (
          <button
            className="topbar-back"
            aria-label={`Back to ${backTo ?? "orchestrator"}`}
            aria-keyshortcuts="Escape"
            title={`Back to ${backTo ?? "orchestrator"} (Esc)`}
            onClick={back}
          >
            <ArrowLeft size={15} aria-hidden="true" />
            <span className="topbar-back-text" aria-hidden="true">
              {backTo ?? "Orchestrator"}
            </span>
            <kbd aria-hidden="true">Esc</kbd>
          </button>
        ) : null}
        {section !== "chat" ? (
          <span className="topbar-title">{sectionTitle(section)}</span>
        ) : diving ? (
          <>
            <span className="thread-color-dot" aria-hidden="true" />
            <h1 className="topbar-title thread-ink">{target?.name}</h1>
            <span className="topbar-model">
              <span className="visually-hidden">, </span>
              {target?.runtime} · {model}
            </span>
            {document.documentElement.dataset.mobile !== "true" && (
              <button
                ref={detailsToggle}
                className={`icon-button ${shown ? "on" : ""}`}
                aria-label={
                  shown ? "Hide thread details" : "Show thread details"
                }
                title={shown ? "Hide thread details" : "Show thread details"}
                aria-expanded={shown}
                aria-controls="twr-inspector"
                onClick={() =>
                  setSelected((id) =>
                    id === target?.id ? undefined : target?.id,
                  )
                }
              >
                {shown ? (
                  <PanelRightClose size={16} />
                ) : (
                  <PanelRightOpen size={16} />
                )}
              </button>
            )}
          </>
        ) : (
          <>
            <svg
              className="orchestrator-mark"
              aria-hidden="true"
              viewBox="0 0 24 24"
            >
              <path
                d="M4 21H20M7 21V4H17V21"
                stroke="currentColor"
                strokeWidth="1.8"
                fill="none"
              />
              <path fill="var(--warning)" d="M11 7h2v4h-2z" />
            </svg>
            <h1 className="topbar-title topbar-orchestrator">Orchestrator</h1>
            {model && (
              <span className="topbar-model">
                <span className="visually-hidden">, </span>· {model}
              </span>
            )}
          </>
        )}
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
      {!phone && (speaking || headerAccessory) && (
        <div className="topbar-accessory">
          {speaking}
          {headerAccessory}
        </div>
      )}
      <div className="topbar-actions">
        {phone && speaking}
        {phone && (waiting > 0 || otherHubsWaiting > 0) && openNeedsYou && (
          <button
            type="button"
            className="topbar-needs-you topbar-badge"
            aria-label={`Needs you: ${waiting + otherHubsWaiting} waiting`}
            aria-pressed={needsYou}
            title={needsYou ? "Close Needs you" : "Open Needs you"}
            onClick={needsYou ? closeNeedsYou : openNeedsYou}
          >
            <span className="topbar-badge-pill">
              <AlertCircle size={13} aria-hidden="true" />
              {waiting + otherHubsWaiting}
            </span>
          </button>
        )}
        {!phone && (
          <UsageButton
            // Each workspace's limits from its own hub: a switch starts afresh.
            // (Its own key: the read-aloud control beside it is keyed by workspace.)
            key={`usage:${workspace}`}
            rpc={rpc}
            revision={usageRevision}
            connected={connected}
            onOpenPage={() => setSection("usage")}
          />
        )}
        <button
          className="topbar-palette"
          aria-label="Commands"
          aria-haspopup="dialog"
          aria-keyshortcuts={mac() ? "Meta+K" : "Control+K"}
          title="Commands"
          onClick={openPalette}
        >
          <kbd aria-hidden="true">{mac() ? "⌘K" : "Ctrl K"}</kbd>
        </button>
        {phone ? (
          <button
            type="button"
            className="icon-button topbar-more"
            aria-label="More actions"
            aria-haspopup="dialog"
            aria-controls="twr-sidebar"
            aria-expanded={sidebar}
            title="Actions, workspaces, Manage and Settings"
            onClick={() => setSidebar(true)}
          >
            <MoreHorizontal size={20} aria-hidden="true" />
          </button>
        ) : (
          <ActionsMenu
            className="conversation-menu"
            label="More actions"
            items={menu}
          />
        )}
      </div>
    </header>
  );
}

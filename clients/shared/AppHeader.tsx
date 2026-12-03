import type { ReactNode, RefObject } from "react";
import {
  ArrowLeft,
  ArrowUpRight,
  Asterisk,
  ChevronRight,
  PanelLeftOpen,
  PanelRightClose,
  PanelRightOpen,
  Plus,
  Search,
  TerminalSquare,
} from "lucide-react";
import { ActionsMenu, type MenuItem } from "./ActionsMenu";
import {
  sectionTitle,
  type Act,
  type HostApi,
  type Permitted,
  type Rpc,
  type Setter,
} from "./appHelpers";
import type { Section } from "./Managers";
import { ReadAloudControl } from "./ReadAloudControl";
import type { Json, Thread } from "./types";
import { UsageButton } from "./UsageLimits";
import { labelOf } from "./workspaceTree";

/** The top bar: the sidebar's toggle, where you are (workspace › conversation or page), the
 * live dot, and search, shell, the actions menu (a phone's) and New thread. */
export function TopBar({
  sidebar,
  setSidebar,
  destination,
  section,
  setDestination,
  workspaces,
  workspace,
  target,
  connected,
  headerAccessory,
  setSearchOpen,
  permitted,
  openShell,
  conversationMenu,
  action,
}: {
  sidebar: boolean;
  setSidebar: Setter<boolean>;
  destination?: string;
  section: Section;
  setDestination: Setter<string | undefined>;
  workspaces: Json[];
  workspace: string;
  target?: Thread;
  connected: boolean;
  headerAccessory?: ReactNode;
  setSearchOpen: Setter<boolean>;
  permitted: Permitted;
  openShell: () => void;
  conversationMenu: MenuItem[];
  action: Act;
}) {
  return (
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
  );
}

/** The conversation's own heading: who it is with, read aloud, usage, the thread's details
 * toggle and the conversation's actions. */
export function ConversationHeading({
  destination,
  setDestination,
  target,
  workspace,
  hostApi,
  rpc,
  connected,
  usageRevision,
  setSection,
  detailsToggle,
  selected,
  setSelected,
  conversationMenu,
}: {
  destination?: string;
  setDestination: Setter<string | undefined>;
  target?: Thread;
  workspace: string;
  hostApi: HostApi;
  rpc: Rpc;
  connected: boolean;
  usageRevision: string;
  setSection: Setter<Section>;
  detailsToggle: RefObject<HTMLButtonElement | null>;
  selected?: string;
  setSelected: Setter<string | undefined>;
  conversationMenu: MenuItem[];
}) {
  return (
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
          {destination ? <ArrowUpRight size={18} /> : <Asterisk size={20} />}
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
                setSelected((id) => (id === target.id ? undefined : target.id))
              }
            >
              {selected === target.id ? (
                <PanelRightClose size={16} />
              ) : (
                <PanelRightOpen size={16} />
              )}
            </button>
          )}
        <ActionsMenu label="Conversation actions" items={conversationMenu} />
      </div>
    </header>
  );
}

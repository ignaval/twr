import {
  AlertCircle,
  Check,
  ChevronRight,
  Plus,
  Search,
  Trash2,
  X,
} from "lucide-react";
import type { Confirmation, HostApi, Permitted, Setter } from "./appHelpers";
import type { Command } from "./commands";
import type { Json } from "./types";
import { Dialog } from "./ui";
import { workspaceId, workspaceLabel } from "./workspaceTree";

/** The error toast, and a success notice's (unless it shows in the inspector). */
export function Toasts({
  error,
  setError,
  notice,
  noticeInInspector,
  setNotice,
}: {
  error: string;
  setError: Setter<string>;
  notice: string;
  noticeInInspector: boolean;
  setNotice: Setter<string>;
}) {
  return (
    <>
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
    </>
  );
}

/** Commands (⌘/Ctrl K): the app's actions, and the CLI's when asked for. */
export function CommandPalette({
  setPalette,
  matching,
  paletteIndex,
  setPaletteIndex,
  query,
  setQuery,
  openOperation,
  selected,
  destination,
  permitted,
  paletteCli,
  setPaletteCli,
  cliCommands,
  hostApi,
  setCliCommands,
  fail,
}: {
  setPalette: Setter<boolean>;
  matching: Command[];
  paletteIndex: number;
  setPaletteIndex: Setter<number>;
  query: string;
  setQuery: Setter<string>;
  openOperation: (command: Command, initialValues?: Json) => void;
  selected?: string;
  destination?: string;
  permitted: Permitted;
  paletteCli: boolean;
  setPaletteCli: Setter<boolean>;
  cliCommands: Command[];
  hostApi: HostApi;
  setCliCommands: Setter<Command[]>;
  fail: (e: unknown) => void;
}) {
  return (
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
            matching[paletteIndex] ? `twr-palette-${paletteIndex}` : undefined
          }
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search actions…"
          onKeyDown={(e) => {
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              setPaletteIndex((i) =>
                matching.length
                  ? (i + (e.key === "ArrowDown" ? 1 : matching.length - 1)) %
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
  );
}

/** Asks before an action that stops, sends or removes something. */
export function ConfirmationDialog({
  confirmation,
  setConfirmation,
}: {
  confirmation: Confirmation;
  setConfirmation: Setter<Confirmation | undefined>;
}) {
  return (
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
  );
}

/** Workspaces: switch to one, remove one, or make a new one. */
export function WorkspacesDialog({
  setWorkspaceModal,
  workspaces,
  workspace,
  connect,
  cliAction,
  hostApi,
  newWorkspace,
  setNewWorkspace,
  fail,
}: {
  setWorkspaceModal: Setter<boolean>;
  workspaces: Json[];
  workspace: string;
  connect: (selector: string, options?: { byId?: boolean }) => Promise<void>;
  cliAction: (path: string, initialValues?: Json) => void;
  hostApi: HostApi;
  newWorkspace: string;
  setNewWorkspace: Setter<string>;
  fail: (e: unknown) => void;
}) {
  return (
    <Dialog
      title="Workspaces"
      subtitle="Each workspace has its own hub, conversation, and threads."
      onClose={() => setWorkspaceModal(false)}
    >
      <div className="operation-fields">
        {workspaces.map((w) => (
          <div className="workspace-row" key={workspaceId(w)}>
            <button
              aria-current={workspaceId(w) === workspace ? "true" : undefined}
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
            Lowercase letters, numbers and hyphens, starting with a letter or
            number; up to 32 characters.
          </span>
          <button className="primary">
            <Plus size={15} />
            Create workspace
          </button>
        </form>
      </div>
    </Dialog>
  );
}

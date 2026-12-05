import { Fragment, useState } from "react";
import { ArrowUpRight, Plus, TerminalSquare } from "lucide-react";
import type { HostApi, Permitted, Rpc, Setter } from "./appHelpers";
import { CommandResult } from "./CommandResult";
import type { Command } from "./commands";
import { useEditorSessions } from "./editors";
import { resolveField, splitFields } from "./fieldChoices";
import { NewThreadLoopLine } from "./LoopViews";
import { JobLog, type Section } from "./Managers";
import { accessOutcome } from "./orchestrator-access";
import type { Json, Thread } from "./types";
import { Dialog, FieldInput, Spinner } from "./ui";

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
export function operationAction(command: Command, again: boolean) {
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

/** A command's form (the palette, a menu, a slash command), and its result once it ran. */
export function OperationDialog({
  operation,
  values,
  setValues,
  view,
  info,
  permitted,
  modelCatalog,
  pickerLists,
  orchestrator,
  fixedThread,
  connected,
  operationBusy,
  setOperation,
  operationError,
  execute,
  moreOpen,
  setMoreOpen,
  result,
  rpc,
  fail,
  setDestination,
  setSelected,
  setSection,
  hostApi,
  workspace,
}: {
  operation: Command;
  values: Record<string, any>;
  setValues: Setter<Record<string, any>>;
  view: { threads: Thread[] };
  info?: Json;
  permitted: Permitted;
  modelCatalog?: Json;
  pickerLists: Record<string, Json>;
  orchestrator?: Thread;
  fixedThread?: string;
  connected: boolean;
  operationBusy: boolean;
  setOperation: Setter<Command | undefined>;
  operationError: string;
  execute: () => Promise<void>;
  moreOpen: boolean;
  setMoreOpen: Setter<boolean>;
  result?: Json;
  rpc: Rpc;
  fail: (e: unknown) => void;
  setDestination: Setter<string | undefined>;
  setSelected: Setter<string | undefined>;
  setSection: Setter<Section>;
  hostApi: HostApi;
  workspace: string;
}) {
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
          <NewThreadLoopLine project={values.project} connected={connected} />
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
      onChange={(value) => setValues((old) => ({ ...old, _cwd: value }))}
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
              onToggle={(event) => setMoreOpen(event.currentTarget.open)}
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
              Runs in this workspace’s embedded terminal. Any interactive
              confirmation or login stays there.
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
              result !== undefined && operation.method === "orchestrator.use"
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
}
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

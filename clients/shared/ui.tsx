import { useHostAPI } from "./host";
import { ThreadSection } from "./WorkerBox";
import {
  isValidElement,
  memo,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { announce, focusableWithin, useModal } from "./a11y";
import { errorMessage } from "./errors";
import { externalLink, linkConfirmation } from "./links";
import { X, LoaderCircle, FolderOpen, Copy, Check, List } from "lucide-react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import type { PluggableList } from "unified";
import type { Field } from "./commands";
import "./forms.css";
export function Spinner() {
  return (
    <LoaderCircle size={16} className="spin" role="img" aria-label="Loading" />
  );
}
export function Dialog({
  title,
  subtitle,
  children,
  onClose,
  wide = false,
}: {
  title: string;
  subtitle?: string;
  children: ReactNode;
  onClose: () => void;
  wide?: boolean;
}) {
  const root = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const subtitleId = useId();
  useModal(root, {
    onClose,
    container: (node) => node.parentElement,
    initialFocus: (node) => {
      const nodes = focusableWithin(node);
      return (
        nodes.find((n) =>
          n.matches("input:not([type=checkbox]), textarea, select"),
        ) || nodes.find((n) => n.matches("button"))
      );
    },
  });
  return (
    <div
      className="scrim"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        className={`dialog ${wide ? "wide" : ""}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={subtitle ? subtitleId : undefined}
        ref={root}
      >
        <header>
          <div>
            <h2 id={titleId}>{title}</h2>
            {subtitle && <p id={subtitleId}>{subtitle}</p>}
          </div>
          <button
            className="icon-button"
            onClick={onClose}
            aria-label="Close dialog"
            title="Close"
          >
            <X size={18} />
          </button>
        </header>
        {children}
      </div>
    </div>
  );
}
/** One field of a command form: its label (naming the control alone), the control, and
 * its description, which describes the control (`aria-describedby`). The label wraps
 * neither the description nor a button beside the control (Choose folder), so neither
 * becomes part of the control's name. */
export function FieldInput({
  field,
  value,
  onChange,
}: {
  field: Field;
  value: any;
  onChange: (v: any) => void;
}) {
  const hostApi = useHostAPI();
  const id = `field-${field.key}`;
  const describedBy = field.description ? `${id}-description` : undefined;
  return (
    <div className={`field ${field.type === "boolean" ? "check-field" : ""}`}>
      <label htmlFor={id} className="field-label">
        {field.label}
        {field.required && (
          <span className="required" aria-hidden="true">
            {" "}
            *
          </span>
        )}
      </label>
      {field.type === "boolean" ? (
        <input
          id={id}
          type="checkbox"
          role={field.switch ? "switch" : undefined}
          checked={!!value}
          aria-describedby={describedBy}
          onChange={(e) => onChange(e.target.checked)}
        />
      ) : (field.type === "model" || field.type === "effort") &&
        field.choices?.length ? (
        <ModelSelect
          id={id}
          value={value ?? ""}
          onChange={onChange}
          choices={field.choices}
          keep={field.keep}
          unset={field.unset}
          custom={field.type === "model"}
          required={field.required}
          describedBy={describedBy}
        />
      ) : field.type === "select" || (isPicker(field) && field.choices) ? (
        <ChoiceSelect
          id={id}
          field={field}
          value={value}
          onChange={onChange}
          describedBy={describedBy}
        />
      ) : field.type === "textarea" ? (
        <textarea
          id={id}
          aria-required={field.required || undefined}
          aria-describedby={describedBy}
          rows={5}
          value={value ?? ""}
          placeholder={field.placeholder}
          onChange={(e) => onChange(e.target.value)}
        />
      ) : (
        <div className="input-with-button">
          <input
            id={id}
            aria-required={field.required || undefined}
            aria-describedby={describedBy}
            type={field.type === "number" ? "number" : "text"}
            value={value ?? ""}
            placeholder={field.placeholder}
            onChange={(e) => onChange(e.target.value)}
            autoComplete="off"
            list={field.options ? `suggest-${field.key}` : undefined}
          />
          {field.options && (
            <datalist id={`suggest-${field.key}`}>
              {field.options.map((option) => (
                <option key={option} value={option} />
              ))}
            </datalist>
          )}
          {field.type === "directory" && (
            <button
              type="button"
              aria-label="Choose folder"
              title="Choose folder"
              onClick={() =>
                void hostApi.pickDirectory().then((path) => {
                  if (path) onChange(path);
                })
              }
            >
              <FolderOpen size={16} />
            </button>
          )}
        </div>
      )}
      {field.description && <small id={describedBy}>{field.description}</small>}
    </div>
  );
}
/** Field types drawn as a list of what the hub has (`shared/fieldChoices.ts`). */
const PICKERS = new Set([
  "thread",
  "runtime",
  "box",
  "account",
  "permission-mode",
  "speaker",
  "job",
  "trash-item",
  "watch",
  "device",
  "memory-note",
  "held",
  "scopes",
]);
function isPicker(field: Field) {
  return !!field.type && PICKERS.has(field.type);
}
/** A select of `field`'s choices (labelled), or its plain `options`: an empty choice first
 * ("Choose…" when required, else what leaving it empty does), and the current value even
 * when the list doesn't have it, so the form sends what it shows. A `custom` picker ends
 * with **Other…** instead, which turns it into a text box (a button turns it back), and
 * shows a value the list lacks there. */
function ChoiceSelect({
  id,
  field,
  value,
  onChange,
  describedBy,
}: {
  id: string;
  field: Field;
  value: any;
  onChange: (v: any) => void;
  describedBy?: string;
}) {
  const current = value === undefined || value === null ? "" : String(value);
  const choices: NonNullable<Field["choices"]> =
    field.choices ?? (field.options || []).map((o) => ({ value: o, label: o }));
  const listed = current === "" || choices.some((c) => c.value === current);
  const custom = !!field.custom && !field.loading;
  const [typing, setTyping] = useState(false);
  // Where focus goes once the control is swapped: the text box after Other…, the list
  // after "Choose from the list".
  const refocus = useRef(false);
  const control = useRef<HTMLInputElement & HTMLSelectElement>(null);
  const asText = custom && (typing || !listed);
  useEffect(() => {
    if (!refocus.current) return;
    refocus.current = false;
    control.current?.focus();
  }, [asText]);
  const empty = field.required
    ? "Choose…"
    : field.empty || (field.keep ? "Keep current" : "Keep default");
  if (asText)
    return (
      <div className="input-with-button">
        <input
          ref={control}
          id={id}
          aria-label={field.label}
          aria-required={field.required || undefined}
          aria-describedby={describedBy}
          type="text"
          value={current}
          placeholder={field.placeholder}
          onChange={(e) => onChange(e.target.value)}
          autoComplete="off"
          spellCheck={false}
        />
        <button
          type="button"
          aria-label={`Choose ${field.label.toLowerCase()} from the list`}
          title="Choose from the list"
          onClick={() => {
            refocus.current = true;
            setTyping(false);
            onChange("");
          }}
        >
          <List size={16} aria-hidden="true" />
        </button>
      </div>
    );
  // A required field whose value is set and listed needs no empty choice; a form opened
  // with a default (`initial`) keeps its "Choose…" only while it has no value. A field
  // whose default is one of its choices ("The project's default") needs none either: an
  // empty "Keep default" would say the same thing twice.
  const explicitDefault =
    field.initial !== undefined &&
    field.initial !== "" &&
    choices.some((c) => c.value === String(field.initial));
  return (
    <select
      ref={control}
      id={id}
      // Named by the field alone: a wrapping label would add the chosen option's text.
      aria-label={field.label}
      aria-required={field.required || undefined}
      aria-describedby={describedBy}
      aria-busy={field.loading || undefined}
      disabled={field.loading}
      value={current}
      onChange={(e) => {
        if (e.target.value === CUSTOM) {
          refocus.current = true;
          setTyping(true);
          onChange("");
        } else onChange(e.target.value);
      }}
    >
      {field.loading ? (
        <option value={current}>Loading…</option>
      ) : (
        <>
          {((!field.required && !explicitDefault) || current === "") && (
            <option value="">{empty}</option>
          )}
          {choices.map((c) => (
            <option key={c.value} value={c.value} title={c.description}>
              {c.label || c.value}
            </option>
          ))}
          {!listed && <option value={current}>{current}</option>}
          {custom && <option value={CUSTOM}>Other…</option>}
        </>
      )}
    </select>
  );
}
const CUSTOM = "\u0000custom";
/** A model (or effort) picker: the runtime's default first (or, with `keep`, keeping the
 * current one, `default` clearing it), the catalog's choices, then (`custom`) a custom id,
 * typed in a text box that a button turns back into the list. A value the list doesn't have
 * shows as a custom id. */
export function ModelSelect({
  id,
  value,
  onChange,
  choices,
  keep = false,
  unset,
  custom = true,
  required = false,
  label,
  describedBy,
}: {
  id?: string;
  value: string;
  onChange: (v: string) => void;
  choices: { value: string; description?: string }[];
  keep?: boolean;
  /** The empty choice takes a configured value, labelled this; `default` is then its own. */
  unset?: string;
  custom?: boolean;
  required?: boolean;
  label?: string;
  describedBy?: string;
}) {
  const named = keep || Boolean(unset);
  const listed =
    value === "" ||
    (named && value === "default") ||
    choices.some((c) => c.value === value);
  const [typing, setTyping] = useState(!listed);
  // A value this list doesn't have, with no custom id to show it in (an effort another
  // runtime took, its runtime since changed), would go out unseen: it goes.
  useEffect(() => {
    if (!custom && value && !listed) onChange("");
  }, [custom, value, listed]);
  if (custom && (typing || !listed))
    return (
      <div className="input-with-button">
        <input
          id={id}
          aria-label={label}
          aria-required={required || undefined}
          aria-describedby={describedBy}
          type="text"
          value={value}
          placeholder="Model id, as the runtime names it"
          onChange={(e) => onChange(e.target.value)}
          autoComplete="off"
          spellCheck={false}
        />
        <button
          type="button"
          aria-label="Choose from the list"
          title="Choose from the list"
          onClick={() => {
            setTyping(false);
            onChange("");
          }}
        >
          <List size={16} />
        </button>
      </div>
    );
  return (
    <select
      id={id}
      aria-label={label}
      aria-required={required || undefined}
      aria-describedby={describedBy}
      value={listed ? value : ""}
      onChange={(e) => {
        if (e.target.value === CUSTOM) {
          setTyping(true);
          onChange("");
        } else onChange(e.target.value);
      }}
    >
      <option value="">
        {keep ? "Keep current" : unset || "Runtime default"}
      </option>
      {named && <option value="default">Runtime default</option>}
      {choices.map((c) => (
        <option key={c.value} value={c.value}>
          {c.description ? `${c.value} — ${c.description}` : c.value}
        </option>
      ))}
      {custom && <option value={CUSTOM}>Custom model id…</option>}
    </select>
  );
}
/** A copy button that says it copied: its icon turns into a check for a moment and a
 * screen reader hears "Copied". A failure goes to `onError` (or is announced). */
export function CopyButton({
  text,
  label,
  className = "icon-button",
  size = 14,
  onError,
}: {
  text: () => string;
  label: string;
  className?: string;
  size?: number;
  onError?: (error: unknown) => void;
}) {
  const hostApi = useHostAPI();
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  return (
    <button
      type="button"
      className={className}
      aria-label={label}
      title={copied ? "Copied" : label}
      onClick={() =>
        void hostApi
          .copyText(text())
          .then(() => {
            setCopied(true);
            announce("Copied");
          })
          .catch((error) => {
            if (onError) onError(error);
            else
              announce("Could not copy: " + errorMessage(error), "assertive");
          })
      }
    >
      {copied ? (
        <Check size={size} aria-hidden="true" />
      ) : (
        <Copy size={size} aria-hidden="true" />
      )}
    </button>
  );
}
/** Opens a link from an agent's text or a terminal: at once when it is what it looks
 * like, after a confirmation showing the full address when not (shared/links.ts). */
type OpenLink = (href: string, text: string, terminal?: boolean) => void;
/** The mounted `LinkConfirm` (the app has one), which shows the confirmation. */
let confirmLinks: OpenLink | undefined;
export function useOpenLink(): OpenLink {
  const hostApi = useHostAPI();
  return (href, text, terminal) => {
    if (confirmLinks) return confirmLinks(href, text, terminal);
    const url = externalLink(href);
    if (!url) return;
    const reason = linkConfirmation({ href, text, terminal });
    if (reason && !window.confirm(reason + "\n\n" + url.href)) return;
    void hostApi.openExternal(url.href).catch(() => {});
  };
}
/** Asks before a link that needs it (`useOpenLink`) opens, showing its full address. */
export function LinkConfirm({
  onError,
}: {
  onError: (error: unknown) => void;
}) {
  const hostApi = useHostAPI();
  const [pending, setPending] = useState<{
    href: string;
    reason: string;
    openable: boolean;
  }>();
  const open = useCallback<OpenLink>(
    (href, text, terminal = false) => {
      const url = externalLink(href);
      if (!url) {
        setPending({
          href,
          reason:
            "Only web and email links open from here. Copy this address to use it.",
          openable: false,
        });
        return;
      }
      const reason = linkConfirmation({ href, text, terminal });
      if (reason) setPending({ href: url.href, reason, openable: true });
      else void hostApi.openExternal(url.href).catch(onError);
    },
    [hostApi, onError],
  );
  useEffect(() => {
    confirmLinks = open;
    return () => {
      if (confirmLinks === open) confirmLinks = undefined;
    };
  }, [open]);
  const close = () => setPending(undefined);
  return (
    <>
      {pending && (
        <Dialog
          title={pending.openable ? "Open this link?" : "Link not opened"}
          subtitle={pending.reason}
          onClose={close}
        >
          <div className="link-confirm">
            <p>{pending.openable ? "It opens:" : "Its address:"}</p>
            <code className="link-destination">{pending.href}</code>
          </div>
          <footer className="dialog-footer">
            <span />
            <div>
              <button type="button" onClick={close}>
                Cancel
              </button>
              {pending.openable ? (
                <button
                  type="button"
                  className="primary"
                  onClick={() => {
                    close();
                    void hostApi.openExternal(pending.href).catch(onError);
                  }}
                >
                  Open link
                </button>
              ) : (
                <CopyButton
                  className="copy-address"
                  text={() => pending.href}
                  label="Copy address"
                  onError={onError}
                />
              )}
            </div>
          </footer>
        </Dialog>
      )}
    </>
  );
}
function textOf(node: ReactNode): string {
  if (node === null || node === undefined || typeof node === "boolean")
    return "";
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textOf).join("");
  if (isValidElement<{ children?: ReactNode }>(node))
    return textOf(node.props.children);
  return "";
}
/** A Markdown link: a web or email link opens (through `useOpenLink`) and names its
 * address on hover; anything else (a path like `src/App.tsx:42`) is code to copy. */
function MarkdownLink({
  href,
  children,
}: {
  href?: string;
  children?: ReactNode;
}) {
  const open = useOpenLink();
  const url = externalLink(href);
  if (!url)
    return (
      <span className="link-text">
        <code title={href || undefined}>{children}</code>
        <CopyButton
          className="icon-button copy-link"
          size={12}
          text={() => href || textOf(children)}
          label={"Copy " + (href || textOf(children))}
        />
      </span>
    );
  return (
    <a
      href={url.href}
      title={url.href}
      onClick={(event) => {
        event.preventDefault();
        open(url.href, textOf(children));
      }}
    >
      {children}
    </a>
  );
}
const markdownComponents = {
  a: ({ href, children }: { href?: string; children?: ReactNode }) => (
    <MarkdownLink href={href}>{children}</MarkdownLink>
  ),
  img: ({ alt }: { alt?: string }) => (
    <span className="muted">[Image: {alt || "attachment"}]</span>
  ),
  // An orchestrator reply's `<thread>` section (ThreadMessage.tsx) that names a thread of the
  // workspace opens its drawer.
  section: ({
    node: _node,
    "data-thread": thread,
    "data-last": last,
    ...props
  }: {
    node?: unknown;
    "data-thread"?: string;
    "data-last"?: string;
    className?: string;
    style?: CSSProperties;
    "aria-label"?: string;
    children?: ReactNode;
  }) =>
    props.className === "thread-message" ? (
      <ThreadSection thread={thread} last={last === "true"} {...props} />
    ) : (
      <section {...props} />
    ),
  pre: ({ children }: { children?: ReactNode }) => (
    <div className="code-block">
      <pre>{children}</pre>
      <CopyButton
        className="copy-code"
        label="Copy code"
        text={() => textOf(children)}
      />
    </div>
  ),
};
export const Markdown = memo(function Markdown({
  text,
  className = "markdown",
  remarkPlugins = [],
}: {
  text: string;
  className?: string;
  remarkPlugins?: PluggableList;
}) {
  return (
    <div className={className}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm, ...remarkPlugins]}
        components={markdownComponents}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
});
export function DataView({ value }: { value: any }) {
  if (value === null || value === undefined)
    return <p className="muted">No data reported.</p>;
  if (typeof value === "string")
    return <pre className="plain-output">{value}</pre>;
  if (typeof value !== "object") return <span>{String(value)}</span>;
  if (Array.isArray(value)) {
    if (!value.length) return <p className="muted">Nothing here yet.</p>;
    if (value.every((v) => v && typeof v === "object" && !Array.isArray(v))) {
      const keys = [...new Set(value.flatMap((v) => Object.keys(v)))]
        .filter((k) =>
          value.some((v) =>
            ["string", "number", "boolean"].includes(typeof v[k]),
          ),
        )
        .slice(0, 8);
      if (keys.length)
        return (
          <div className="data-table-wrap">
            <table className="data-table">
              <thead>
                <tr>
                  {keys.map((k) => (
                    <th key={k}>{k.replaceAll("_", " ")}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {value.map((row, i) => (
                  <tr key={row.id || row.name || i}>
                    {keys.map((k) => (
                      <td key={k}>
                        {typeof row[k] === "object"
                          ? "—"
                          : String(row[k] ?? "—")}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
            <details>
              <summary>Full details</summary>
              <pre>{JSON.stringify(value, null, 2)}</pre>
            </details>
          </div>
        );
    }
    return (
      <div className="data-list">
        {value.map((v, i) => (
          <DataView key={i} value={v} />
        ))}
      </div>
    );
  }
  return (
    <div className="record">
      {Object.entries(value).map(([key, item]) => (
        <div key={key} className="record-field">
          <span className="record-label">{key.replaceAll("_", " ")}</span>
          {item && typeof item === "object" ? (
            <details open={Array.isArray(item) && item.length < 8}>
              <summary>
                {Array.isArray(item) ? `${item.length} items` : "Details"}
              </summary>
              <DataView value={item} />
            </details>
          ) : (
            <span className="record-value">{String(item ?? "—")}</span>
          )}
        </div>
      ))}
    </div>
  );
}
export function Empty({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children?: ReactNode;
}) {
  return (
    <div className="empty">
      <div className="empty-mark">
        twr<span>_</span>
      </div>
      <h2>{title}</h2>
      <p>{description}</p>
      {children}
    </div>
  );
}
export function formatNumber(number: number) {
  return new Intl.NumberFormat(undefined, {
    notation: "compact",
    maximumFractionDigits: 1,
  }).format(number);
}
export function ResourceTable({
  rows,
  columns,
  actions,
  empty = "Nothing here yet.",
}: {
  rows: any[];
  columns: { key: string; label: string; render?: (row: any) => ReactNode }[];
  actions?: (row: any) => ReactNode;
  empty?: string;
}) {
  if (!rows.length) return <p className="muted table-empty">{empty}</p>;
  return (
    <div className="data-table-wrap">
      <table className="data-table resource-table">
        <thead>
          <tr>
            {columns.map((c) => (
              <th key={c.key}>{c.label}</th>
            ))}
            {actions && <th>Actions</th>}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, i) => (
            <tr key={row.item || row.job || row.id || row.name || i}>
              {columns.map((c) => (
                <td key={c.key}>
                  {c.render ? c.render(row) : String(row[c.key] ?? "—")}
                </td>
              ))}
              {actions && (
                <td>
                  <div className="row-actions">{actions(row)}</div>
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

import { useEffect, useId, useRef, useState, type PointerEvent } from "react";
import {
  defaultLayout,
  initializeLayout,
  PANE_LIMITS,
  paneMaximum,
  textSizeChoices,
  updateLayout,
  useLayoutPreferences,
} from "./layoutPreferences";
import { Toggle } from "./Toggle";

export function LayoutOptions() {
  const prefs = useLayoutPreferences();
  const ids = useId();
  const size = (kind: "textSize" | "codeSize", label: string) => (
    <div className="layout-size">
      <label htmlFor={`${ids}-${kind}`}>{label}</label>
      <select
        id={`${ids}-${kind}`}
        value={String(prefs[kind])}
        onChange={(e) => updateLayout({ [kind]: Number(e.target.value) })}
      >
        {textSizeChoices(kind, prefs[kind]).map((c) => (
          <option key={c.value} value={c.value}>
            {c.label}
          </option>
        ))}
      </select>
    </div>
  );
  return (
    <section className="settings-section layout-options">
      <h2>Layout & text</h2>
      <p>
        These apply to this device. On a phone, text also follows your system
        text size.
      </p>
      <Toggle
        label="Compact layout"
        detail="Tighter spacing, so more fits on screen."
        checked={prefs.density === "compact"}
        onChange={(on) =>
          updateLayout({ density: on ? "compact" : "comfortable" })
        }
      />
      <Toggle
        label="Pin crew as a rail"
        detail="Show your threads as a narrow column at the left of the conversation instead of a row under the header. Wide windows only."
        checked={prefs.crew === "rail"}
        onChange={(on) => updateLayout({ crew: on ? "rail" : "strip" })}
      />
      {size("textSize", "Interface text")}
      {size("codeSize", "Code & terminal text")}
      <button onClick={() => updateLayout(defaultLayout)}>
        Reset layout & text
      </button>
    </section>
  );
}

export function PaneResize({ pane }: { pane: "sidebar" | "inspector" }) {
  const prefs = useLayoutPreferences();
  const handle = useRef<HTMLDivElement>(null);
  const [rendered, setRendered] = useState(prefs[pane]);
  const [maximum, setMaximum] = useState<number>(PANE_LIMITS[pane].max);
  const drag = useRef<{
    x: number;
    width: number;
    pointer: number;
    latest: number;
    oldWidth: string;
    oldMin: string;
  } | null>(null);
  const minimum = PANE_LIMITS[pane].min;
  useEffect(() => {
    initializeLayout();
    const node = handle.current?.parentElement;
    if (!node) return;
    const measure = () => {
      const width = node.getBoundingClientRect().width;
      if (width) setRendered(Math.round(width));
      // The worker panel shares the work area with the conversation (and a pinned crew
      // rail, which keeps its width).
      const rail = node.parentElement?.querySelector(":scope > .crew-rail");
      const available =
        (node.parentElement?.getBoundingClientRect().width || innerWidth) -
        (rail?.getBoundingClientRect().width || 0);
      setMaximum(paneMaximum(pane, innerWidth, available));
    };
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    if (node.parentElement) observer.observe(node.parentElement);
    // A crew rail pinned or unpinned while the pane is open.
    const children = new MutationObserver(measure);
    if (node.parentElement)
      children.observe(node.parentElement, { childList: true });
    window.addEventListener("resize", measure);
    measure();
    return () => {
      observer.disconnect();
      children.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, [pane]);
  const finish = () => {
    const node = handle.current?.parentElement;
    const previous = drag.current;
    drag.current = null;
    if (node && previous) {
      node.style.width = previous.oldWidth;
      node.style.minWidth = previous.oldMin;
      if (Math.abs(previous.latest - previous.width) >= 1)
        updateLayout({ [pane]: previous.latest });
    }
    document.documentElement.classList.remove("resizing-pane");
  };
  useEffect(() => finish, []);
  const move = (event: PointerEvent<HTMLDivElement>) => {
    const previous = drag.current;
    const node = handle.current?.parentElement;
    if (!previous || !node || previous.pointer !== event.pointerId) return;
    const value = Math.max(
      minimum,
      Math.min(
        maximum,
        previous.width +
          (event.clientX - previous.x) * (pane === "sidebar" ? 1 : -1),
      ),
    );
    previous.latest = value;
    // Preview on the pane itself: no disk writes or terminal theme updates during a drag.
    node.style.width = `${value}px`;
    node.style.minWidth = `${value}px`;
  };
  return (
    <div
      ref={handle}
      role="separator"
      tabIndex={0}
      aria-label={pane === "sidebar" ? "Resize sidebar" : "Resize thread panel"}
      aria-controls={`twr-${pane}`}
      aria-orientation="vertical"
      aria-valuemin={minimum}
      aria-valuemax={maximum}
      aria-valuenow={Math.min(maximum, Math.max(minimum, rendered))}
      aria-valuetext={`${rendered} pixels`}
      className={`pane-resize pane-resize-${pane}`}
      title="Drag to resize or use the arrow keys (Shift for bigger steps). Double-click to reset."
      onPointerDown={(event) => {
        const node = event.currentTarget.parentElement;
        if (event.button !== 0 || !node) return;
        event.preventDefault();
        event.currentTarget.setPointerCapture(event.pointerId);
        const width = node.getBoundingClientRect().width;
        drag.current = {
          x: event.clientX,
          width,
          pointer: event.pointerId,
          latest: width,
          oldWidth: node.style.width,
          oldMin: node.style.minWidth,
        };
        document.documentElement.classList.add("resizing-pane");
      }}
      onPointerMove={move}
      onPointerUp={finish}
      onPointerCancel={finish}
      onLostPointerCapture={finish}
      onDoubleClick={() => updateLayout({ [pane]: defaultLayout[pane] })}
      onKeyDown={(event) => {
        if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key))
          return;
        event.preventDefault();
        const width =
          handle.current?.parentElement?.getBoundingClientRect().width ||
          rendered;
        const value =
          event.key === "Home"
            ? minimum
            : event.key === "End"
              ? maximum
              : width +
                (event.key === "ArrowRight" ? 1 : -1) *
                  (event.shiftKey ? 50 : 10) *
                  (pane === "sidebar" ? 1 : -1);
        const clamped = Math.max(minimum, Math.min(maximum, value));
        if (event.key.startsWith("Arrow") && Math.abs(clamped - width) < 1)
          return;
        updateLayout({ [pane]: clamped });
      }}
    />
  );
}

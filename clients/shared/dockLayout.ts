// How the attention dock (AttentionDock.tsx) fits a request into the room it has: which parts
// of the card stay put as it scrolls. The answers come first: a person must see Allow and Deny
// without looking for them, however long the request is and however little room the keyboard
// leaves. The rule is pure, so it is tested without a DOM; `dockArea` feeds it what it measures.
import { scrollCue } from "./scrollCue";

/** What stays put as a request scrolls: its header at the top and its answers at the bottom,
 * the answers alone, or nothing (they scroll with the rest). */
export type DockPin = "all" | "answers" | "none";

/**
 * What to pin in an area `area` px tall. The header gives way first, then the answers: only
 * when they don't fit whole (a question with many long options), since pinned answers taller
 * than their area could never be scrolled to their first one.
 */
export function dockPin({
  area,
  header,
  answers,
  bar,
  line,
}: {
  area: number;
  /** The card's header. */
  header: number;
  /** The row of answers, its padding included. */
  answers: number;
  /** What the dock's own controls cover at the area's top (0: they are above it). */
  bar: number;
  /** One line of the request: a header and answers with nothing between say too little. */
  line: number;
}): DockPin {
  if (header + answers + line <= area) return "all";
  return Math.max(bar, 0) + answers <= area ? "answers" : "none";
}

/** A request's card, or a spoken approval's (VoiceConfirmCard.tsx). */
const HEADER = ".attention-card > header, .voice-confirm-head";
const ANSWERS = ".attention-options, .voice-confirm-buttons";

/** A ref for the dock's scrolling area: keeps on it `data-pin` (`dockPin`),
 * `--pinned-answers` (the height the cue for more sits above), and on the dock `--dock-bar`
 * (the width its own controls take of the header under them) and `--dock-header` (that
 * header's height), as the request, its answers, the text size and the room change, along
 * with that cue (`scrollCue`). A request whose header can't
 * stay starts at its text, not at its header: what is asked shows beside its answers. The next
 * request starts at its own top, wherever the last one was scrolled to. Pinning changes no height, so measuring again finds the same. The returned cleanup stops it. */
export function dockArea(node: HTMLElement | null) {
  if (!node) return;
  const stopCue = scrollCue(node);
  if (typeof ResizeObserver === "undefined") return stopCue;
  let frame = 0;
  /** The card shown. */
  let shown: Element | null = null;
  /** The card already scrolled to its text. */
  let started: Element | null = null;
  const update = () => {
    frame = 0;
    const answers = node.querySelector<HTMLElement>(ANSWERS);
    const header = node.querySelector<HTMLElement>(HEADER);
    const dock = node.parentElement;
    const bar = dock?.querySelector<HTMLElement>(
      ".attention-dock-bar.floating",
    );
    const height = header?.offsetHeight ?? 0;
    const pin = answers
      ? dockPin({
          area: node.clientHeight,
          header: height,
          answers: answers.offsetHeight,
          bar: bar?.offsetHeight ?? 0,
          line: parseFloat(getComputedStyle(node).lineHeight) || 20,
        })
      : "none";
    node.dataset.pin = pin;
    if (bar) dock?.style.setProperty("--dock-bar", `${bar.offsetWidth + 14}px`);
    dock?.style.setProperty("--dock-header", `${height}px`);
    const card = node.firstElementChild;
    if (shown !== card) {
      if (shown) node.scrollTop = 0;
      shown = card;
    }
    if (pin === "answers" && started !== card) {
      started = card;
      if (!node.scrollTop) node.scrollTop = height;
    }
    node.style.setProperty(
      "--pinned-answers",
      answers && pin !== "none" ? `${answers.offsetHeight}px` : "0px",
    );
  };
  const schedule = () => {
    if (!frame) frame = requestAnimationFrame(update);
  };
  const resized = new ResizeObserver(schedule);
  const observe = () => {
    resized.disconnect();
    resized.observe(node);
    for (const part of [
      ...node.querySelectorAll(`${HEADER}, ${ANSWERS}`),
      ...(node.parentElement?.querySelectorAll(".attention-dock-bar") ?? []),
    ])
      resized.observe(part);
  };
  observe();
  update();
  // Another request, or this one's answers redrawn (sent, an error).
  const changed =
    typeof MutationObserver === "undefined"
      ? undefined
      : new MutationObserver(() => {
          observe();
          schedule();
        });
  changed?.observe(node, { childList: true, subtree: true });
  return () => {
    if (frame) cancelAnimationFrame(frame);
    resized.disconnect();
    changed?.disconnect();
    stopCue?.();
  };
}

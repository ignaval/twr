import { useEffect, useRef, useState, type RefObject } from "react";
import { armed, armsIn, hidden, shown, type Arming } from "./arming";

/** How much of a decision button must show for it to count as on screen. */
const SHOWN_RATIO = 0.5;

/** Whether buttons with these vertical centres can never all show at once in `room` px: a
 * question with many long options on a phone with its keyboard up, which scrolls through
 * them (dockLayout.ts). */
export function outgrows(centres: number[], room: number): boolean {
  return (
    centres.length > 1 && Math.max(...centres) - Math.min(...centres) > room
  );
}

/** The height `node` shows through: the window's, or a box's around it that clips it. */
function roomOf(node: HTMLElement): number {
  let room = window.innerHeight;
  for (let box = node.parentElement; box; box = box.parentElement)
    if (box.clientHeight && getComputedStyle(box).overflowY !== "visible")
      room = Math.min(room, box.clientHeight);
  return room;
}

/** Tracks how long an attention card's decision buttons have been on screen: from mount, or
 * from when they scroll into view, and again from zero after any of them leaves it, the
 * window is hidden or something covers the card (`obscured`: a modal dialog, the sidebar
 * drawer, the command palette, an inspector over the conversation). `identity` restarts it
 * for a new item or revision.
 *
 * `target` holds the decision buttons: each one is observed, not the area around them, so
 * a card whose buttons are scrolled out of their box while its note field shows never arms.
 * Buttons that can't all show at once (`outgrows`) arm each by itself, as they scroll into
 * view. `state(button)` is that button's; `armed` says whether any answers now. */
export function useArming(
  target: RefObject<HTMLElement | null>,
  identity: string,
  obscured = false,
) {
  /** Since when all of them have shown, and since when each has. */
  const state = useRef<Arming>({});
  const each = useRef(new Map<Element, Arming>());
  const apart = useRef(false);
  const [isArmed, setArmed] = useState(false);
  useEffect(() => {
    state.current = hidden();
    each.current = new Map();
    apart.current = false;
    setArmed(false);
    const node = target.current;
    const observable = !!node && typeof IntersectionObserver !== "undefined";
    const buttons = node ? [...node.querySelectorAll("button")] : [];
    const watched: Element[] = buttons.length ? buttons : node ? [node] : [];
    // Each watched button's latest report.
    const seen = new Map<Element, boolean>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const update = () => {
      clearTimeout(timer);
      const now = performance.now();
      const live = !obscured && document.visibilityState !== "hidden";
      const on = (button: Element) =>
        live && (!observable || seen.get(button) === true);
      state.current =
        live && (!observable || watched.every(on))
          ? shown(state.current, now)
          : hidden();
      for (const button of watched)
        each.current.set(
          button,
          on(button) ? shown(each.current.get(button) ?? {}, now) : hidden(),
        );
      apart.current =
        observable &&
        buttons.length > 1 &&
        outgrows(
          buttons.map((button) => {
            const box = button.getBoundingClientRect();
            return box.top + box.height / 2;
          }),
          roomOf(node),
        );
      const counted = apart.current
        ? [...each.current.values()]
        : [state.current];
      setArmed(counted.some((one) => armed(one, now)));
      const waits = counted
        .map((one) => armsIn(one, now))
        .filter((wait): wait is number => !!wait);
      if (waits.length) timer = setTimeout(update, Math.min(...waits));
    };
    let observer: IntersectionObserver | undefined;
    if (observable) {
      observer = new IntersectionObserver(
        (entries) => {
          for (const entry of entries)
            seen.set(
              entry.target,
              entry.isIntersecting &&
                (entry.intersectionRatio ?? 1) >= SHOWN_RATIO,
            );
          update();
        },
        { threshold: [0, SHOWN_RATIO, 1] },
      );
      for (const button of watched) observer.observe(button);
    } else update();
    document.addEventListener("visibilitychange", update);
    return () => {
      clearTimeout(timer);
      observer?.disconnect();
      document.removeEventListener("visibilitychange", update);
    };
  }, [identity, obscured]);
  return {
    armed: isArmed,
    state: (button: Element | null | undefined): Arming =>
      apart.current && button
        ? (each.current.get(button) ?? hidden())
        : state.current,
  };
}

/** Whether `button` is on screen and nothing covers it now: the point at its centre is the
 * button's own. Checked as a click or a key answers, on top of the arming: a dialog, a
 * drawer or a panel that slid over it since takes the answer instead. Where the page has no
 * layout to ask (`elementFromPoint` missing), only that it is still in the document. */
export function uncovered(button: Element | null | undefined): boolean {
  if (!button?.isConnected) return false;
  if (typeof document.elementFromPoint !== "function") return true;
  const box = button.getBoundingClientRect();
  if (box.width <= 0 || box.height <= 0) return false;
  const x = box.left + box.width / 2;
  const y = box.top + box.height / 2;
  if (x < 0 || y < 0 || x >= window.innerWidth || y >= window.innerHeight)
    return false;
  const hit = document.elementFromPoint(x, y);
  return !!hit && button.contains(hit);
}

import { useEffect, useRef, useState, type RefObject } from "react";
import { armed, armsIn, hidden, shown, type Arming } from "./arming";

/** How much of a decision button must show for it to count as on screen. */
const SHOWN_RATIO = 0.5;

/** Tracks how long an attention card's decision buttons have been on screen: from mount, or
 * from when they scroll into view, and again from zero after any of them leaves it, the
 * window is hidden or something covers the card (`obscured`: a modal dialog, the sidebar
 * drawer, the command palette, an inspector over the conversation). `identity` restarts it
 * for a new item or revision.
 *
 * `target` holds the decision buttons: each one is observed, not the area around them, so
 * a card whose buttons are scrolled out of their box while its note field shows never arms. */
export function useArming(
  target: RefObject<HTMLElement | null>,
  identity: string,
  obscured = false,
) {
  const state = useRef<Arming>({});
  const [isArmed, setArmed] = useState(false);
  useEffect(() => {
    state.current = hidden();
    setArmed(false);
    const node = target.current;
    const observable = !!node && typeof IntersectionObserver !== "undefined";
    const buttons = node ? [...node.querySelectorAll("button")] : [];
    const watched: Element[] = buttons.length ? buttons : node ? [node] : [];
    // Each watched button's latest report: on screen only while every one of them is.
    const seen = new Map<Element, boolean>();
    const onScreen = () =>
      !observable || watched.every((button) => seen.get(button) === true);
    let timer: ReturnType<typeof setTimeout> | undefined;
    const update = () => {
      clearTimeout(timer);
      const now = performance.now();
      state.current =
        !obscured && onScreen() && document.visibilityState !== "hidden"
          ? shown(state.current, now)
          : hidden();
      setArmed(armed(state.current, now));
      const wait = armsIn(state.current, now);
      if (wait) timer = setTimeout(update, wait);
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
  return { armed: isArmed, state: () => state.current };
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

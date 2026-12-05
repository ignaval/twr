/** Whether a scrolling area holds more than it shows below its bottom edge (a pixel's
 * rounding aside). */
export function moreBelow({
  scrollTop,
  clientHeight,
  scrollHeight,
}: {
  scrollTop: number;
  clientHeight: number;
  scrollHeight: number;
}) {
  return scrollTop + clientHeight < scrollHeight - 1;
}

/** A ref for a scrolling area: marks it `data-more="below"` while it holds more than it
 * shows below its bottom edge, for the style to draw a cue there (in a short window a
 * request's answers can sit below the fold of the area that holds it). Kept as the area
 * scrolls, resizes and as its contents change; the returned cleanup stops it. */
export function scrollCue(node: HTMLElement | null) {
  if (!node) return;
  let frame = 0;
  const update = () => {
    frame = 0;
    if (moreBelow(node)) node.dataset.more = "below";
    else delete node.dataset.more;
  };
  const schedule = () => {
    if (!frame) frame = requestAnimationFrame(update);
  };
  update();
  node.addEventListener("scroll", schedule, { passive: true });
  const resized =
    typeof ResizeObserver === "undefined"
      ? undefined
      : new ResizeObserver(schedule);
  // The area's own size, and each request's (a card that grows or shrinks).
  const observe = () => {
    if (!resized) return;
    resized.disconnect();
    resized.observe(node);
    for (const child of node.children) resized.observe(child);
  };
  observe();
  const changed =
    typeof MutationObserver === "undefined"
      ? undefined
      : new MutationObserver(() => {
          observe();
          schedule();
        });
  changed?.observe(node, { childList: true });
  return () => {
    if (frame) cancelAnimationFrame(frame);
    node.removeEventListener("scroll", schedule);
    resized?.disconnect();
    changed?.disconnect();
  };
}

/** How far to scroll an area down for `target` to show in full, from both boxes on screen:
 * nothing when it already does, and never so far that `target`'s top passes the area's. */
export function revealBy(
  area: { top: number; bottom: number },
  target: { top: number; bottom: number },
) {
  if (target.bottom <= area.bottom + 1) return 0;
  return Math.max(
    0,
    Math.min(target.bottom - area.bottom, target.top - area.top),
  );
}

/** A ref for Needs you's scrolling area: as it opens, it scrolls just far enough for the
 * first request's answers to show in full. In a short window its heading and filters with
 * the request's own header and body fill the area, and its answers sat below the fold,
 * where they never arm (shared/useArming.ts) until scrolled to. It waits for a request
 * still to come, does it once, and not after the person has scrolled or moved in it. The
 * returned cleanup stops it. */
export function revealFirstAnswers(node: HTMLElement | null) {
  if (!node) return;
  let frame = 0;
  let done = false;
  const stop = () => {
    done = true;
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    changed?.disconnect();
    for (const event of USER_SCROLL) node.removeEventListener(event, stop);
  };
  const reveal = () => {
    frame = 0;
    if (done) return;
    const answers = node.querySelector(".attention-options");
    if (!answers) return;
    stop();
    node.scrollTop += revealBy(
      node.getBoundingClientRect(),
      answers.getBoundingClientRect(),
    );
  };
  const schedule = () => {
    if (!frame && !done) frame = requestAnimationFrame(reveal);
  };
  const changed =
    typeof MutationObserver === "undefined"
      ? undefined
      : new MutationObserver(schedule);
  changed?.observe(node, { childList: true, subtree: true });
  for (const event of USER_SCROLL)
    node.addEventListener(event, stop, { passive: true });
  schedule();
  return stop;
}

/** What the person does to scroll an area themselves. */
const USER_SCROLL = ["wheel", "touchstart", "pointerdown", "keydown"];

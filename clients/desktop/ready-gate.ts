// Events for the page that only it can act on (the tray's Start Hands-Free), held until it
// says it is ready: a window the tray just opened has no page listening yet, and one that
// reloads has none for a moment. Ready is the app having connected its workspace
// (shared/App.tsx's `onReady`, through `twr:app-ready`).

/** How long a held event stays wanted: one asked for long before is not acted on late. */
export const READY_WAIT_MS = 30_000;

export class ReadyGate<T> {
  private ready = false;
  private held: { event: T; at: number }[] = [];
  constructor(
    private readonly deliver: (event: T) => void,
    private readonly now: () => number = Date.now,
  ) {}
  /** The page is gone or loading again: events wait for it. */
  reset() {
    this.ready = false;
  }
  /** The page is ready: what waited goes to it, in order, unless it waited too long. */
  open() {
    this.ready = true;
    const held = this.held;
    this.held = [];
    const now = this.now();
    for (const { event, at } of held)
      if (now - at <= READY_WAIT_MS) this.deliver(event);
  }
  /** Delivers it now, or once the page is ready. `same` holds it once only. */
  post(event: T, same?: (held: T) => boolean) {
    if (this.ready) {
      this.deliver(event);
      return;
    }
    if (same) this.held = this.held.filter((held) => !same(held.event));
    this.held.push({ event, at: this.now() });
  }
}

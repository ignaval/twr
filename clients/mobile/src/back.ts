/**
 * Android's back button: it steps back as Esc does. It always sends the page a cancelable
 * Escape: the top dialog or sheet closes on it (hands-free's, the ⋯ sheet, a form), and App
 * steps back toward the orchestrator's conversation (a worker's peek, Needs you, an open
 * menu, a worker's conversation, another page: useAppShortcuts.ts), each saying so by
 * preventing its default. Only when nothing took it does back go back in the web view's
 * history, or, with none, leave the app (minimized, as back does by default).
 */
export function handleBack(
  doc: Pick<Document, "dispatchEvent">,
  canGoBack: boolean,
  { back, minimize }: { back: () => void; minimize: () => void },
): "closed" | "back" | "minimized" {
  const escape = new KeyboardEvent("keydown", {
    key: "Escape",
    code: "Escape",
    bubbles: true,
    cancelable: true,
  });
  // dispatchEvent answers false once a listener prevented the default.
  if (!doc.dispatchEvent(escape) || escape.defaultPrevented) return "closed";
  if (canGoBack) {
    back();
    return "back";
  }
  minimize();
  return "minimized";
}

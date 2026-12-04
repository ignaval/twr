import { useEffect, useRef, useState } from "react";
import { focusableWithin, useModal } from "./a11y";

/** Whether the sidebar drawer is open, and whether the window is narrow (800 px or less).
 *
 * The sidebar is a drawer over the conversation at every width (the header's ≡, Ctrl/⌘ B, a
 * phone's More): it starts closed on every start and is never saved open, so the
 * conversation, its crew and its requests are what a window opens on. While open it is
 * modal (`sidebarModal`): focus stays in it, Esc closes it and focus goes back to what
 * opened it. A foldable's left pane, where the phone's stylesheet keeps it in place, is the
 * exception: there it is a pane, not a dialog. */
export function useSidebar() {
  const [sidebar, setSidebar] = useState(false);
  const [narrow, setNarrow] = useState(
    () => window.matchMedia("(max-width:800px)").matches,
  );
  const sidebarRef = useRef<HTMLElement>(null);
  const sidebarModal =
    sidebar && document.documentElement.dataset.fold !== "vertical";
  useModal(sidebarRef, {
    active: sidebarModal,
    onClose: () => setSidebar(false),
    inertBackground: false,
    initialFocus: (root) =>
      focusableWithin(root).find((node) =>
        node.matches('[aria-current="page"], [aria-current="location"]'),
      ),
  });
  useEffect(() => {
    const media = window.matchMedia("(max-width:800px)");
    const change = () => setNarrow(media.matches);
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, []);
  return { sidebar, setSidebar, narrow, sidebarRef, sidebarModal };
}

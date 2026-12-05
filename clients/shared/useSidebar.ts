import { useEffect, useRef, useState } from "react";
import { focusableWithin, useModal } from "./a11y";

/** Whether a media query matches, following it as the window changes. */
export function useMediaQuery(query: string) {
  const [matches, setMatches] = useState(
    () =>
      typeof window.matchMedia === "function" &&
      window.matchMedia(query).matches,
  );
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const media = window.matchMedia(query);
    const change = () => setMatches(media.matches);
    change();
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, [query]);
  return matches;
}

/** Whether the app is laid out for a phone: the mobile app (`data-mobile`) in a window
 * narrower than 800 points, followed as it turns or folds (LoopViews' `isPhone`, live). A
 * tablet, a phone sideways or an unfolded foldable is laid out as on the desktop, and so is
 * a half-open foldable whose left pane holds the sidebar (`data-fold="vertical"`): its
 * pinned sidebar and the phone's ⋯ sheet would be two of the same. */
export function usePhone() {
  const narrow = useMediaQuery("(max-width: 799px)");
  const foldPane = useFoldPane();
  return (
    narrow &&
    !foldPane &&
    typeof document !== "undefined" &&
    document.documentElement.dataset.mobile === "true"
  );
}

/** Whether a foldable's left pane holds the sidebar (`data-fold="vertical"`, set by the
 * phone's layout as the posture changes). */
function useFoldPane() {
  const read = () => document.documentElement.dataset.fold === "vertical";
  const [pane, setPane] = useState(read);
  useEffect(() => {
    if (typeof MutationObserver === "undefined") return;
    const observer = new MutationObserver(() => setPane(read()));
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-fold"],
    });
    setPane(read());
    return () => observer.disconnect();
  }, []);
  return pane;
}

/** Whether the sidebar drawer is open, and whether the window is narrow (800 px or less).
 *
 * The sidebar is a drawer over the conversation at every width (the header's ≡, Ctrl/⌘ B; a
 * phone's ⋯ and crew `+N`, where it is a sheet from the bottom): it starts closed on every
 * start and is never saved open, so the conversation, its crew and its requests are what a
 * window opens on. While open it is
 * modal (`sidebarModal`): the page behind it is inert (but for its scrim, which closes it),
 * focus stays in it, Esc closes it and focus goes back to what opened it. A foldable's left
 * pane, where the phone's stylesheet keeps it in place, is the exception: there it is a pane,
 * not a dialog, and always shows (`sidebarShown`). */
export function useSidebar() {
  const [sidebar, setSidebar] = useState(false);
  const narrow = useMediaQuery("(max-width:800px)");
  const foldPane = useFoldPane();
  const sidebarRef = useRef<HTMLElement>(null);
  const sidebarModal = sidebar && !foldPane;
  useModal(sidebarRef, {
    active: sidebarModal,
    onClose: () => setSidebar(false),
    initialFocus: (root) =>
      focusableWithin(root).find((node) =>
        node.matches('[aria-current="page"], [aria-current="location"]'),
      ),
  });
  return {
    sidebar,
    setSidebar,
    narrow,
    sidebarRef,
    sidebarModal,
    /** On screen: open as a drawer, or a foldable's left pane. */
    sidebarShown: sidebar || foldPane,
  };
}

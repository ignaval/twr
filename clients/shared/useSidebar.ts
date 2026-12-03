import { useEffect, useRef, useState } from "react";
import { focusableWithin, useModal } from "./a11y";

/** Whether the sidebar shows, and whether the window is narrow (800 px or less), where the
 * sidebar is an overlay sheet ("More") and modal (`sidebarModal`), and starts closed. */
export function useSidebar() {
  const [sidebar, setSidebar] = useState(() => window.innerWidth > 800);
  const [narrow, setNarrow] = useState(
    () => window.matchMedia("(max-width:800px)").matches,
  );
  const sidebarRef = useRef<HTMLElement>(null);
  // On narrow layouts the sidebar is an overlay sheet ("More"): treat it as modal.
  const sidebarModal = narrow && sidebar;
  useModal(sidebarRef, {
    active: sidebarModal,
    onClose: () => setSidebar(false),
    inertBackground: false,
    initialFocus: (root) =>
      focusableWithin(root).find((node) =>
        node.matches('[aria-current="page"]'),
      ),
  });
  // Whether the sidebar shows in the wide layout, kept while the window is narrow (where the
  // sidebar is the More sheet and starts closed) so that widening the window brings back what
  // the wide layout had. A tiling window manager (Hyprland on Omarchy) narrows and widens the
  // window each time another one opens or closes beside it.
  const wideSidebar = useRef(true);
  useEffect(() => {
    if (!narrow) wideSidebar.current = sidebar;
  }, [narrow, sidebar]);
  useEffect(() => {
    const media = window.matchMedia("(max-width:800px)");
    const change = () => {
      setNarrow(media.matches);
      setSidebar(media.matches ? false : wideSidebar.current);
    };
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, []);
  return { sidebar, setSidebar, narrow, sidebarRef, sidebarModal };
}

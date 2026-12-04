import { Bell, LayoutGrid, MessageSquare, MoreHorizontal } from "lucide-react";
import type { Setter } from "./appHelpers";
import type { Section } from "./Managers";
import type { ViewState } from "./types";

/** The phone app's tab bar (`data-mobile`): Chat, Needs you (the conversation with its
 * attention dock expanded: every request as cards), Threads and More (the sidebar). */
export function MobileTabs({
  section,
  setSection,
  needsYou,
  setNeedsYou,
  view,
  sidebar,
  setSidebar,
}: {
  section: Section;
  setSection: Setter<Section>;
  needsYou: boolean;
  setNeedsYou: Setter<boolean>;
  view: ViewState;
  sidebar: boolean;
  setSidebar: Setter<boolean>;
}) {
  const chat = section === "chat";
  return (
    <nav className="mobile-tabs" aria-label="Main navigation">
      <button
        aria-current={chat && !needsYou ? "page" : undefined}
        onClick={() => {
          setSection("chat");
          setNeedsYou(false);
          setSidebar(false);
        }}
      >
        <MessageSquare size={19} />
        <span>Chat</span>
      </button>
      <button
        aria-current={chat && needsYou ? "page" : undefined}
        onClick={() => {
          setSection("chat");
          setNeedsYou(true);
          setSidebar(false);
        }}
      >
        <Bell size={19} />
        <span>
          Needs you
          {view.attention.length ? ` · ${view.attention.length}` : ""}
        </span>
      </button>
      <button
        aria-current={section === "grid" ? "page" : undefined}
        onClick={() => {
          setSection("grid");
          setSidebar(false);
        }}
      >
        <LayoutGrid size={19} />
        <span>Threads</span>
      </button>
      <button
        aria-expanded={sidebar}
        aria-controls="twr-sidebar"
        onClick={() => setSidebar((v) => !v)}
      >
        <MoreHorizontal size={19} />
        <span>More</span>
      </button>
    </nav>
  );
}

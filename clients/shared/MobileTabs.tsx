import { Bell, LayoutGrid, MessageSquare, MoreHorizontal } from "lucide-react";
import type { Setter } from "./appHelpers";
import type { Section } from "./Managers";
import type { ViewState } from "./types";

/** A narrow window's sections (Chat, Needs you, Threads, More: the sidebar's sheet), under
 * the work area. */
export function CompactNav({
  section,
  setSection,
  view,
  sidebar,
  setSidebar,
}: {
  section: Section;
  setSection: Setter<Section>;
  view: ViewState;
  sidebar: boolean;
  setSidebar: Setter<boolean>;
}) {
  return (
    <nav className="compact-nav" aria-label="Sections">
      <button
        aria-current={section === "chat" ? "page" : undefined}
        onClick={() => {
          setSection("chat");
        }}
      >
        <MessageSquare size={15} />
        Chat
      </button>
      <button
        aria-current={section === "attention" ? "page" : undefined}
        onClick={() => setSection("attention")}
      >
        <Bell size={15} />
        Needs you
        {view.attention.length > 0 && (
          <>
            {" "}
            <span className="count">{view.attention.length}</span>
          </>
        )}
      </button>
      <button
        aria-current={section === "grid" ? "page" : undefined}
        onClick={() => setSection("grid")}
      >
        <LayoutGrid size={15} />
        Threads
      </button>
      <button
        aria-expanded={sidebar}
        aria-controls="twr-sidebar"
        onClick={() => setSidebar((v) => !v)}
      >
        <MoreHorizontal size={16} />
        More
      </button>
    </nav>
  );
}

/** The phone app's tab bar (`data-mobile`): Chat, Needs you, Threads and More. */
export function MobileTabs({
  section,
  setSection,
  view,
  sidebar,
  setSidebar,
}: {
  section: Section;
  setSection: Setter<Section>;
  view: ViewState;
  sidebar: boolean;
  setSidebar: Setter<boolean>;
}) {
  return (
    <nav className="mobile-tabs" aria-label="Main navigation">
      <button
        aria-current={section === "chat" ? "page" : undefined}
        onClick={() => {
          setSection("chat");
          setSidebar(false);
        }}
      >
        <MessageSquare size={19} />
        <span>Chat</span>
      </button>
      <button
        aria-current={section === "attention" ? "page" : undefined}
        onClick={() => {
          setSection("attention");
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

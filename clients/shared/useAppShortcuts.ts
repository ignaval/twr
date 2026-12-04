import { useEffect, type RefObject } from "react";
import type { Act, Permitted, Setter } from "./appHelpers";
import { stepTextSize, textSizeShortcut } from "./layoutPreferences";
import type { Section } from "./Managers";

/** The app's keyboard shortcuts (Esc, ⌘/Ctrl F, N, K, B, G, ⇧F, comma, text size), and an
 * open actions menu closing on Esc or a click outside it.
 *
 * Esc steps back toward the orchestrator's conversation: it closes the `/usage` panel, then
 * Needs you (the attention dock's expanded view), a thread's details, a worker's
 * conversation, and leaves any other page. ⌘/Ctrl B opens and closes the sidebar drawer,
 * the one shortcut that works while it is open (its own Esc closes it too). */
export function useAppShortcuts({
  connectionRef,
  liveView,
  setSearchOpen,
  actionRef,
  setQuery,
  setPalette,
  setSidebar,
  section,
  setSection,
  needsYou,
  setNeedsYou,
  setFocus,
  permitted,
  usagePanel,
  setUsagePanel,
  input,
  selected,
  setSelected,
  destination,
  setDestination,
}: {
  connectionRef: RefObject<boolean>;
  liveView: RefObject<boolean>;
  setSearchOpen: Setter<boolean>;
  actionRef: RefObject<Act>;
  setQuery: Setter<string>;
  setPalette: Setter<boolean>;
  setSidebar: Setter<boolean>;
  section: Section;
  setSection: Setter<Section>;
  needsYou: boolean;
  setNeedsYou: Setter<boolean>;
  setFocus: Setter<boolean>;
  permitted: Permitted;
  usagePanel: boolean;
  setUsagePanel: Setter<boolean>;
  input: RefObject<HTMLTextAreaElement | null>;
  selected?: string;
  setSelected: Setter<string | undefined>;
  destination?: string;
  setDestination: Setter<string | undefined>;
}) {
  useEffect(() => {
    const keyboard = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const mac = ["darwin", "ios"].includes(
        document.documentElement.dataset.platform || "",
      );
      const mod = mac ? event.metaKey : event.ctrlKey;
      const toggleSidebar =
        mod && !event.shiftKey && event.key.toLowerCase() === "b";
      // The sidebar drawer is a dialog of the app's own: ⌘/Ctrl B closes it as it opened it.
      // Any other dialog takes every key.
      if (
        document.querySelector("[role=dialog]:not(#twr-sidebar)") ||
        (document.getElementById("twr-sidebar")?.getAttribute("role") ===
          "dialog" &&
          !toggleSidebar)
      )
        return;
      const menu = document.querySelector<HTMLDetailsElement>(
        ".actions-menu[open]",
      );
      if (event.key === "Escape" && menu) {
        event.preventDefault();
        menu.removeAttribute("open");
        menu.querySelector<HTMLElement>("summary")?.focus();
        return;
      }
      if (
        mod &&
        event.key.toLowerCase() === "f" &&
        !event.shiftKey &&
        !(event.target as HTMLElement)?.closest(".terminal-surface")
      ) {
        event.preventDefault();
        if (connectionRef.current && liveView.current) setSearchOpen(true);
        return;
      }
      const inTerminal = (event.target as HTMLElement)?.closest(
        ".terminal-surface",
      );
      if (inTerminal) return;
      const textStep = textSizeShortcut(event, mac);
      if (textStep) {
        event.preventDefault();
        stepTextSize(textStep, "keyboard");
        return;
      }
      if (mod && event.key.toLowerCase() === "n") {
        event.preventDefault();
        actionRef.current("new");
        return;
      }
      if (mod && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setQuery("");
        setPalette(true);
        return;
      }
      if (toggleSidebar) {
        event.preventDefault();
        setSidebar((v) => !v);
        return;
      }
      if (mod && event.key.toLowerCase() === "g") {
        event.preventDefault();
        setSection((v) => (v === "grid" ? "chat" : "grid"));
      }
      if (
        mod &&
        (!mac || event.shiftKey) &&
        event.key.toLowerCase() === "f" &&
        !(event.target instanceof HTMLInputElement) &&
        !(event.target instanceof HTMLTextAreaElement)
      ) {
        event.preventDefault();
        setFocus((v) => !v);
      }
      if (mod && event.key === "," && permitted("admin")) {
        event.preventDefault();
        setSection("settings");
      }
      if (event.key === "Escape") {
        // The `/usage` panel above the message box closes first, a draft in the box or not
        // (a menu of the box's own that took the Esc has prevented it): Esc from the box
        // would otherwise leave the conversation with the panel still open.
        if (usagePanel && !event.defaultPrevented) {
          setUsagePanel(false);
          input.current?.focus();
          return;
        }
        if (event.target instanceof HTMLTextAreaElement && event.target.value)
          return;
        if (event.target instanceof HTMLInputElement) return;
        if (section !== "chat") {
          setSection("chat");
          return;
        }
        if (needsYou) setNeedsYou(false);
        else if (selected) setSelected(undefined);
        else if (destination) setDestination(undefined);
        input.current?.focus();
      }
    };
    const closeMenu = (event: PointerEvent) => {
      if (
        event.target instanceof Element &&
        event.target.closest(".actions-menu")
      )
        return;
      document.querySelector(".actions-menu[open]")?.removeAttribute("open");
    };
    window.addEventListener("keydown", keyboard);
    window.addEventListener("pointerdown", closeMenu);
    return () => {
      window.removeEventListener("keydown", keyboard);
      window.removeEventListener("pointerdown", closeMenu);
    };
  }, [selected, destination, usagePanel, section, needsYou]);
}

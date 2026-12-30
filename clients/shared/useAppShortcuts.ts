import { useEffect, type RefObject } from "react";
import { closeMenus, openMenus } from "./ActionsMenu";
import type { Act, Permitted, Setter } from "./appHelpers";
import { stepTextSize, textSizeShortcut } from "./layoutPreferences";
import type { Section } from "./Managers";

/** The app's keyboard shortcuts (Esc, ⌘/Ctrl F, N, K, B, G, ⇧F, comma, text size), and the
 * open actions menus closing on Esc, a click outside them or the drawer opening.
 *
 * Esc steps back toward the orchestrator's conversation: it closes a worker's peek (the
 * drawer as a modal sheet) first, then the `/usage` panel, Needs you (the attention dock's
 * expanded view), a thread's details, a worker's conversation, and leaves any other page;
 * whatever it does, it prevents the event's default, which the phone's back button reads.
 * ⌘/Ctrl B opens and closes the sidebar drawer, the one shortcut that works while it is open
 * (its own Esc closes it too). */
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
  closeSelected,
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
  /** Closes the thread drawer as its ✕ does, giving focus back to what opened it. */
  closeSelected: () => void;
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
      // A worker's drawer as a sheet (the peek) is too: Esc closes it, from anywhere. Any
      // other dialog takes every key.
      const dialogs = [...document.querySelectorAll("[role=dialog]")];
      const peek = dialogs.some((dialog) => dialog.id === "twr-inspector");
      if (
        dialogs.some(
          (dialog) =>
            dialog.id !== "twr-sidebar" && dialog.id !== "twr-inspector",
        ) ||
        (dialogs.some((dialog) => dialog.id === "twr-sidebar") &&
          !toggleSidebar) ||
        (peek && event.key !== "Escape")
      )
        return;
      const menus = openMenus();
      if (event.key === "Escape" && menus.length) {
        event.preventDefault();
        // The one focus is in (else the last opened) gives it back to its button.
        const menu =
          menus.find((open) => open.contains(document.activeElement)) ||
          menus[menus.length - 1];
        closeMenus();
        menu.querySelector<HTMLElement>("summary")?.focus();
        return;
      }
      if (
        mod &&
        event.key.toLowerCase() === "f" &&
        !event.shiftKey &&
        !(event.target as HTMLElement)?.closest?.(".terminal-surface")
      ) {
        event.preventDefault();
        if (connectionRef.current && liveView.current) setSearchOpen(true);
        return;
      }
      const inTerminal = (event.target as HTMLElement)?.closest?.(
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
        // The drawer opens over the page: a menu open on it closes.
        closeMenus();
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
        // Whatever Esc closes or leaves, it says so (`preventDefault`): the phone's back
        // button, which sends it, then goes no further (mobile/src/back.ts). With nothing
        // left to step back from, back leaves the app.
        const handled = () => event.preventDefault();
        // The peek lies over everything else: it closes first.
        if (peek && selected) {
          if (
            (event.target instanceof HTMLTextAreaElement &&
              event.target.value) ||
            event.target instanceof HTMLInputElement
          )
            return;
          handled();
          closeSelected();
          return;
        }
        // The `/usage` panel above the message box closes first, a draft in the box or not
        // (a menu of the box's own that took the Esc has prevented it): Esc from the box
        // would otherwise leave the conversation with the panel still open.
        if (usagePanel) {
          handled();
          setUsagePanel(false);
          input.current?.focus();
          return;
        }
        if (event.target instanceof HTMLTextAreaElement && event.target.value)
          return;
        if (event.target instanceof HTMLInputElement) return;
        if (section !== "chat") {
          handled();
          setSection("chat");
          return;
        }
        if (needsYou) {
          handled();
          setNeedsYou(false);
        } else if (selected) {
          // Wherever focus was: the drawer gives it back to what opened it.
          handled();
          closeSelected();
          return;
        } else if (destination) {
          handled();
          setDestination(undefined);
        }
        // Back with nothing to close (a synthetic Esc) leaves the app: no keyboard first.
        if (event.defaultPrevented || event.isTrusted) input.current?.focus();
      }
    };
    // A press anywhere but in an open menu closes it: every one open, not only the first.
    const closeMenu = (event: PointerEvent) =>
      closeMenus(
        event.target instanceof Element
          ? event.target.closest(".actions-menu")
          : null,
      );
    window.addEventListener("keydown", keyboard);
    window.addEventListener("pointerdown", closeMenu);
    return () => {
      window.removeEventListener("keydown", keyboard);
      window.removeEventListener("pointerdown", closeMenu);
    };
  }, [selected, destination, usagePanel, section, needsYou]);
}

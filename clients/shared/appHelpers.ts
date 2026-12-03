import type { Dispatch, SetStateAction } from "react";
import { Activity, FileText, Server, Settings2, Trash2 } from "lucide-react";
import { omarchyProperties } from "./omarchy";
import { navSection, type Section } from "./settingsModel";
import type {
  Attention,
  DesktopAPI,
  Json,
  OperationOptions,
  ViewState,
} from "./types";

/* App's module-level helpers and the types its parts share (App.tsx and the components
 * split out of it: Sidebar, AppHeader, AttentionViews, Inspector, ...). */

export type Setter<T> = Dispatch<SetStateAction<T>>;
export type HostApi = DesktopAPI;
export type Rpc = (method: string, params?: Json) => Promise<Json>;
/** Whether this device has a scope (`operate`, `admin`, `terminal`): the local app has all. */
export type Permitted = (scope: string) => boolean;
/** Opens a command's form (`action` in App). */
export type Act = (
  id: string,
  initialValues?: Json,
  options?: OperationOptions,
) => void;
/** The confirmation dialog's request (`setConfirmation` in App). */
export interface Confirmation {
  title: string;
  detail: string;
  /** The confirming button's label: the action it takes. */
  action: string;
  /** Something stops, goes or is interrupted: the button says so in danger style. */
  destructive?: boolean;
  run: () => void;
  /** A second way to go on, beside the confirming button (a switch without its summary). */
  alt?: { action: string; run: () => void };
}

export const noAttention: Attention[] = [];
export const initial: ViewState = {
  threads: [],
  attention: [],
  decisions: [],
  decisions_seen: 0,
  head: 0,
};
/** The Manage pages, then Settings. Other sections render one of these pages (Boxes and
 * Usage are parts of Machines & accounts and Activity; Read aloud and Hub & storage are
 * Settings pages): `navSection` says which entry is current for them. */
export const nav: { id: Section; label: string; icon: typeof Activity }[] = [
  { id: "accounts", label: "Machines & accounts", icon: Server },
  { id: "jobs", label: "Activity", icon: Activity },
  { id: "memory", label: "Context & memory", icon: FileText },
  { id: "trash", label: "Trash", icon: Trash2 },
  { id: "settings", label: "Settings", icon: Settings2 },
];
/** The words the topbar shows for a section. */
export function sectionTitle(section: Section): string {
  if (section === "grid") return "Threads";
  if (section === "attention") return "Needs you";
  if (section === "decisions") return "Decisions";
  return nav.find((n) => n.id === navSection(section))?.label || "";
}
/** A list of strings saved in local storage; anything else there reads as empty. */
export function storedList(key: string): string[] {
  try {
    const saved = JSON.parse(localStorage.getItem(key) || "[]");
    return Array.isArray(saved)
      ? saved.filter((v): v is string => typeof v === "string").slice(0, 256)
      : [];
  } catch {
    return [];
  }
}
/** Draw with the selected Omarchy theme (Linux, System appearance): every token comes from
 * `omarchyProperties`, which keeps the theme's colours where they read and adjusts the
 * others (shared/omarchy.ts). A theme without a usable background and text: the app's own. */
export function applyOmarchyTheme(
  theme: Record<string, string> | null | undefined,
) {
  const root = document.documentElement;
  const properties = omarchyProperties(theme);
  root.dataset.omarchy = properties ? "true" : "false";
  if (!properties) return;
  for (const [name, value] of Object.entries(properties))
    root.style.setProperty(name, value);
}

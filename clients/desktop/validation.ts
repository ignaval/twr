import { z } from "zod";
import { SUMMARY_MAX_ITEMS } from "../shared/attentionSummary";
/** A workspace's id (`twr_core::paths::workspace_id_error`): what its data directory,
 * socket and branches are named by, and what the app keeps a workspace by. */
export const workspaceIdSchema = z
  .string()
  .regex(/^(?:[a-z0-9]|[a-z0-9][a-z0-9-]{0,30}[a-z0-9])$/);
/** A workspace selector: its name or its id (`twr_core::paths::workspace_name_error`): up to
 * 64 characters, any case, spaces and punctuation, but no control character, no space at
 * either end and no `-` first. */
export const workspaceSchema = z
  .string()
  .refine(
    (name) =>
      name.length > 0 &&
      [...name].length <= 64 &&
      !/\p{Cc}/u.test(name) &&
      name.trim() === name &&
      !name.startsWith("-"),
    { message: "Invalid workspace name" },
  );
export const argsSchema = z
  .array(
    z
      .string()
      .max(65536)
      .refine((v) => !v.includes("\0")),
  )
  .max(256);
const roots = new Set([
  "hub",
  "update",
  "info",
  "usage",
  "thread",
  "orchestrator",
  "say",
  "send",
  "wait",
  "attach",
  "respond",
  "attention",
  "mode",
  "model",
  "rename",
  "stop",
  "park",
  "trim",
  "resume",
  "compact",
  "delete",
  "trash",
  "log",
  "job",
  "loop",
  "speech",
  "speak",
  "remote",
  "events",
  "context",
  "memory",
  "control",
  "terminal-setup",
  "ws",
  "box",
  "boxes",
  "account",
  "runner",
  "--help",
  "--version",
]);
export function cliArgs(input: unknown): string[] {
  const args = argsSchema.parse(input);
  if (!args.length || !roots.has(args[0]))
    throw new Error("Choose a supported twr command");
  const boundaries = [
    args.indexOf("--"),
    args[0] === "box" && args[1] === "add"
      ? args.findIndex(
          (arg) => arg === "--command" || arg.startsWith("--command="),
        )
      : -1,
  ].filter((index) => index >= 0);
  const separator = boundaries.length ? Math.min(...boundaries) : -1;
  if (
    args
      .slice(0, separator < 0 ? args.length : separator)
      .some((arg) => /^(?:--socket|--workspace)(?:=|$)|^-w/.test(arg))
  )
    throw new Error(
      "Commands stay in the selected workspace; socket and workspace overrides are not accepted",
    );
  if (args[0] === "update")
    throw new Error(
      "Update the desktop application using its installer. Its bundled engine must stay matched to the application.",
    );
  if (args[0] === "hub" && args[1] !== "stop")
    throw new Error(
      "The app starts the independent hub when connecting. A foreground hub cannot run inside an app terminal.",
    );
  return args;
}
export function nonInteractiveArgs(input: unknown): string[] {
  const args = cliArgs(input);
  if (!(args[0] === "ws" && ["list", "new"].includes(args[1])))
    throw new Error("Run interactive CLI workflows in an embedded terminal");
  return args;
}
export function workspaceArgs(args: string[], workspace: string): string[] {
  const global =
    args[0] === "runner" ||
    args[0] === "remote" ||
    (["speak", "speech"].includes(args[0]) &&
      args.includes("--all-workspaces"));
  return [...(global ? [] : ["-w", workspace]), ...args];
}
export function externalUrl(input: unknown): string {
  const url = new URL(z.string().max(8192).parse(input));
  if (!["https:", "http:", "mailto:"].includes(url.protocol))
    throw new Error("Only web and email links may open externally");
  return url.href;
}
export const terminalSchema = z
  .object({
    args: argsSchema.optional(),
    cwd: z.string().min(1).max(4096).optional(),
    title: z.string().max(120).optional(),
    shell: z.boolean().optional(),
  })
  .strict();
export const sizeSchema = z.object({
  cols: z.number().int().min(2).max(500),
  rows: z.number().int().min(1).max(300),
});
/** Labels in a summary are short; never reject a summary for their length. */
const label = (max: number) =>
  z.string().transform((value) => value.slice(0, max));
/** `app-attention`: what waits on the user, in every workspace (shared/attentionSummary.ts). */
export const attentionSummarySchema = z
  .object({
    count: z.number().int().min(0).max(100000),
    items: z
      .array(
        z
          .object({
            workspace: z.string().min(1).max(64),
            workspaceName: label(64).optional(),
            thread: z.string().max(200),
            title: label(200),
            summary: label(300),
            id: z.string().min(1).max(200),
            revision: z.number().int().min(0),
            reason: z.string().max(40),
            card: z
              .enum([
                "confirm",
                "land",
                "delete",
                "loop_setup",
                "loop_stuck",
                "offline",
              ])
              .optional(),
            incomplete: z.boolean().optional(),
          })
          .strict(),
      )
      .max(SUMMARY_MAX_ITEMS),
    workspaces: z
      .array(
        z
          .object({
            name: z.string().min(1).max(64),
            stream: z.string().max(200).optional(),
          })
          .strict(),
      )
      .max(256),
    loops: z
      .array(
        z
          .object({
            workspace: z.string().min(1).max(64),
            thread: z.string().max(200),
            title: label(200),
            id: z.string().min(1).max(200),
            words: label(200),
          })
          .strict(),
      )
      .max(SUMMARY_MAX_ITEMS)
      .optional(),
  })
  .strict();

/**
 * Whether a CLI command runs while no workspace is connected: listing the workspaces, always
 * (the root's, `twr ws`), so a workspace that could not be opened (removed, say) leaves the
 * app able to pick another; and making one only while this session never had a workspace
 * connected (`everConnected` false: none could be opened at start, the default one removed,
 * say), so it isn't stuck. Once one was, a failed switch refuses it: the user picked another
 * workspace, and nothing is made in the one shown before.
 */
export function runsWithoutWorkspace(words: string[], everConnected: boolean) {
  return (
    words[0] === "ws" &&
    (words.length === 1 ||
      (words[1] === "list" && words.length <= 4) ||
      (!everConnected && words[1] === "new" && words.length === 3))
  );
}

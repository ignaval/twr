/** Only these providers, endpoints and vocabulary have been evaluated. */
export const providers = ["scribe", "gemini", "grok"] as const;
export type SpeechProvider = (typeof providers)[number];
export const cloudLabels = {
  scribe: "ElevenLabs Scribe v2",
  gemini: "Gemini Transcribe 1",
  grok: "Grok Voice Transcribe 2.0",
};
export const publicTerms = [
  "Claude",
  "ChatGPT",
  "Codex",
  "Dilo",
  "Grok",
  "TWR",
  "API",
  "GitHub",
  "TypeScript",
  "Omarchy",
  "diff",
  "merge",
  "Build",
] as const;

// No operation ever returns a credential, a URL or provider diagnostics.
export type CloudRequest =
  | { action: "status" }
  | { action: "enable"; provider: SpeechProvider; key: string }
  | { action: "forget" }
  | { action: "begin" }
  | { action: "finish"; id: string; wav: Uint8Array }
  | { action: "cancel"; id: string };
export interface CloudReply {
  provider?: SpeechProvider;
  id?: string;
  text?: string;
  problem?: string;
}
export type CloudAPI = (request: CloudRequest) => Promise<CloudReply>;
export type CloudNotice = Pick<CloudReply, "provider" | "problem">;

import type { SpeechProvider } from "./cloudSpeech";

export const replyProviders = {
  scribe: "ElevenLabs Flash v2.5",
  gemini: "Gemini 3.8 Flash TTS",
  grok: "Grok Voice",
};
export const replyVoices: Record<SpeechProvider, Record<string, string>> = {
  scribe: {
    OZ0L6eISlOejga3XjDFt: "Talia",
    gOupLcAkjEnguROwi4oS: "Darian",
    "6WwXjDDEMyNmFG95zycZ": "Eldrin",
  },
  gemini: { Kore: "Kore", Puck: "Puck", Aoede: "Aoede" },
  grok: { ara: "Ara", eve: "Eve", rex: "Rex" },
};
// ElevenLabs IDs copied from My Voices are single alphanumeric path segments.
// A custom ID avoids a Voices Read permission and an extra account lookup.
export function validReplyVoice(provider: SpeechProvider, id: string) {
  return (
    Object.hasOwn(replyVoices[provider], id) ||
    (provider === "scribe" && /^[A-Za-z0-9]{20}$/.test(id))
  );
}
export type ReplyLanguage = "en" | "es";
export interface ReplyChoice {
  provider: SpeechProvider;
  en: string;
  es: string;
}
export type ReplySetup = ReplyChoice &
  ({ source: "new"; key: string } | { source: "saved" | "dictation" });
export type ReplyRequest =
  | { action: "status" | "forget" | "stop" }
  | ({ action: "enable" } & ReplySetup)
  | ({ action: "preview"; lang: ReplyLanguage } & ReplySetup);
export interface ReplyStatus {
  enabled?: ReplyChoice & { source: "saved" | "dictation" };
  dictation?: SpeechProvider;
  problem?: string;
}
export type ReplyAPI = (req: ReplyRequest) => Promise<ReplyStatus>;

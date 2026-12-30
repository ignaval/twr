import { randomUUID } from "node:crypto";
import { z } from "zod";
import {
  providers,
  publicTerms,
  type CloudReply,
  type SpeechProvider,
} from "../shared/cloudSpeech";
import type { SecureStore } from "./secure-store";

export const dictationSettings = z
  .object({
    provider: z.enum(providers),
    key: z
      .string()
      .trim()
      .min(12)
      .max(512)
      .regex(/^[!-~]+$/),
  })
  .strict();
type Settings = z.infer<typeof dictationSettings>;
const id = z.string().uuid();
const MAX_SAMPLES = 16000 * 120;
export const cloudRequest = z.discriminatedUnion("action", [
  z.object({ action: z.literal("status") }).strict(),
  dictationSettings.extend({ action: z.literal("enable") }).strict(),
  z.object({ action: z.literal("forget") }).strict(),
  z.object({ action: z.literal("begin") }).strict(),
  z.object({ action: z.literal("cancel"), id }).strict(),
  z
    .object({
      action: z.literal("finish"),
      id,
      wav: z
        .instanceof(Uint8Array)
        .refine(
          (w) => w.byteLength >= 8044 && w.byteLength <= 44 + MAX_SAMPLES * 2,
        ),
    })
    .strict(),
]);

// Accept exactly the PCM layout produced by encodeWav, with no other metadata.
function speech(wav: Uint8Array) {
  const bytes = Buffer.from(wav.buffer, wav.byteOffset, wav.byteLength);
  if (
    bytes.length % 2 ||
    bytes.toString("ascii", 0, 4) !== "RIFF" ||
    bytes.readUInt32LE(4) !== bytes.length - 8 ||
    bytes.toString("ascii", 8, 16) !== "WAVEfmt " ||
    bytes.readUInt32LE(16) !== 16 ||
    bytes.readUInt16LE(20) !== 1 ||
    bytes.readUInt16LE(22) !== 1 ||
    bytes.readUInt32LE(24) !== 16000 ||
    bytes.readUInt32LE(28) !== 32000 ||
    bytes.readUInt16LE(32) !== 2 ||
    bytes.readUInt16LE(34) !== 16 ||
    bytes.toString("ascii", 36, 40) !== "data" ||
    bytes.readUInt32LE(40) !== bytes.length - 44
  )
    return false;
  let voiced = 0;
  for (let i = 44; i < bytes.length; i += 2)
    if (Math.abs(bytes.readInt16LE(i)) > 200 && ++voiced >= 160) return true;
  return false;
}

const endpoints: Record<SpeechProvider, string> = {
  scribe: "https://api.elevenlabs.io/v1/speech-to-text",
  grok: "https://api.x.ai/v1/stt",
  gemini: "https://generativelanguage.googleapis.com/v1beta/interactions",
};

function payload({ provider, key }: Settings, wav: Uint8Array): RequestInit {
  if (provider === "gemini")
    return {
      headers: { "Content-Type": "application/json", "x-goog-api-key": key },
      body: JSON.stringify({
        model: "gemini-transcribe-1",
        store: false,
        input: [
          {
            type: "user_input",
            content: [
              {
                type: "audio",
                mime_type: "audio/wav",
                data: Buffer.from(wav).toString("base64"),
              },
            ],
          },
        ],
        generation_config: {
          transcription_config: {
            mode: { type: "verbatim" },
            custom_vocabulary: publicTerms,
          },
        },
      }),
    };
  const form = new FormData();
  const headers: Record<string, string> = {};
  if (provider === "scribe") {
    headers["xi-api-key"] = key;
    form.set("model_id", "scribe_v2");
    form.set("tag_audio_events", "false");
  } else {
    headers.Authorization = "Bearer " + key;
    form.set("model", "grok-voice-transcribe-2.0");
    form.set("format", "false");
  }
  for (const term of publicTerms)
    form.append(provider === "scribe" ? "keyterms" : "keyterm", term);
  form.set(
    "file",
    new Blob([new Uint8Array(wav)], { type: "audio/wav" }),
    "command.wav",
  );
  return { headers, body: form };
}

function transcript(provider: SpeechProvider, data: unknown) {
  if (!data || typeof data !== "object") return;
  const value = data as Record<string, unknown>;
  if (value.error || (value.status && value.status !== "completed")) return;
  let text = value.text;
  if (provider === "gemini") {
    // Interactions returns model_output steps. Never include input, reasoning or tools.
    const output = Array.isArray(value.steps)
      ? value.steps
          .filter((step) => step?.type === "model_output")
          .flatMap((step) => step.content)
      : value.outputs;
    if (
      !Array.isArray(output) ||
      !output.every(
        (item) => item?.type === "text" && typeof item.text === "string",
      )
    )
      return;
    text = output.map((item) => item.text).join("");
  }
  if (
    typeof text !== "string" ||
    text.length > 16000 ||
    /[\u0000-\u0008\u000b-\u001f]/.test(text)
  )
    return;
  return text.trim().replace(/\s+/g, " ") || undefined;
}

export const dictationSlot = "manual-transcription";
const locked = "Unlock your system keychain to manage cloud dictation.";
const unavailable = "Cloud speech unavailable. Using local recognition.";
const changed = "Cloud dictation changed. Using local recognition.";

/** One app, one provider, one completed recording per ticket. No ambient input,
 * project context, local corrections, audio logs or automatic network retries. */
export class CloudRecognizer {
  private active?: {
    id: string;
    config: Settings;
    abort: AbortController;
    sent: boolean;
  };
  private generation = 0;
  constructor(
    private store: Pick<SecureStore, "read" | "write" | "delete"> &
      Partial<Pick<SecureStore, "has">>,
    private send: typeof fetch = fetch,
    private timeout = 8000,
  ) {}

  cancel() {
    this.generation++;
    this.active?.abort.abort();
    this.active = undefined;
  }

  async handle(
    input: unknown,
    allowed: () => boolean = () => false,
  ): Promise<CloudReply> {
    const parsed = cloudRequest.safeParse(input);
    if (!parsed.success)
      return {
        problem:
          "Invalid speech settings or recording. Check your secret API key.",
      };
    const req = parsed.data;
    if (req.action === "cancel") {
      if (this.active?.id === req.id) this.cancel();
      return {};
    }
    if (req.action === "finish") {
      const session = this.active;
      if (!session || session.id !== req.id || session.sent || !allowed())
        return { problem: changed };
      session.sent = true;
      const { config, abort } = session;
      const timer = setTimeout(() => abort.abort(), this.timeout);
      try {
        if (!speech(req.wav))
          return {
            problem: "No clear speech detected. Using local recognition.",
          };
        const response = await this.send(endpoints[config.provider], {
          ...payload(config, req.wav),
          method: "POST",
          redirect: "error",
          credentials: "omit",
          signal: abort.signal,
        });
        if (!response.ok) {
          await response.body?.cancel().catch(() => {});
          const problem = [400, 401, 403].includes(response.status)
            ? "Check your speech API key and provider access. Using local recognition."
            : response.status === 429
              ? "Cloud quota or rate limit reached. Using local recognition."
              : unavailable;
          return { problem };
        }
        const text = transcript(config.provider, await response.json());
        if (this.active !== session || abort.signal.aborted || !allowed())
          return { problem: changed };
        return text && !text.includes(config.key)
          ? { text, provider: config.provider }
          : { problem: unavailable };
      } catch {
        return { problem: unavailable };
      } finally {
        clearTimeout(timer);
        if (this.active === session) this.active = undefined;
      }
    }
    try {
      if (req.action === "forget") {
        this.cancel();
        await this.store.delete(dictationSlot);
        return {};
      }
      if (req.action === "enable") {
        this.cancel();
        await this.store.write(
          dictationSlot,
          JSON.stringify({ provider: req.provider, key: req.key }),
        );
        return { provider: req.provider };
      }
      if (req.action === "begin") {
        if (!allowed()) return {};
        this.cancel();
      }
      const generation = this.generation;
      if (this.store.has && !this.store.has(dictationSlot)) return {};
      const raw = await this.store.read(dictationSlot);
      if (!raw) return {};
      const config = dictationSettings.parse(JSON.parse(raw));
      if (req.action === "status") return { provider: config.provider };
      if (generation !== this.generation || !allowed()) return {};
      const id = randomUUID();
      this.active = { id, config, abort: new AbortController(), sent: false };
      return { id, provider: config.provider };
    } catch {
      return { problem: req.action === "begin" ? unavailable : locked };
    }
  }
}

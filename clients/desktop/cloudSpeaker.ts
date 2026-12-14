import { z } from "zod";
import { providers } from "../shared/cloudSpeech";
import {
  validReplyVoice,
  type ReplyLanguage,
  type ReplyStatus,
  type ReplySetup,
} from "../shared/replySpeech";
import type { SecureStore } from "./secure-store";
import { dictationSettings, dictationSlot } from "./cloudRecognizer";
import { audioProblem, streamAudio } from "./replyAudio";

const slot = "spoken-replies";
const fields = {
  provider: z.enum(providers),
  en: z.string().max(64),
  es: z.string().max(64),
};
function validVoices({ provider, en, es }: z.infer<typeof choice>) {
  return [en, es].every((v) => validReplyVoice(provider, v));
}
const choice = z.object(fields);
const stored = choice
  .extend({ key: dictationSettings.shape.key.optional() })
  .strict()
  .refine(validVoices);
const own = {
  ...fields,
  source: z.literal("new"),
  key: dictationSettings.shape.key,
};
const known = { ...fields, source: z.enum(["saved", "dictation"]) };
const preview = { action: z.literal("preview"), lang: z.enum(["en", "es"]) };
export const replyRequest = z
  .union([
    z.object({ action: z.literal("status") }).strict(),
    z.object({ action: z.literal("forget") }).strict(),
    z.object({ action: z.literal("stop") }).strict(),
    z.object({ action: z.literal("enable"), ...own }).strict(),
    z.object({ action: z.literal("enable"), ...known }).strict(),
    z.object({ ...preview, ...own }).strict(),
    z.object({ ...preview, ...known }).strict(),
  ])
  .refine((req) => !("source" in req) || validVoices(req));

const sample = {
  en: "The tests passed. Your changes are ready for review.",
  es: "Las pruebas pasaron. Ya puedes revisar los cambios.",
};
const playbackProblem =
  "Could not play the voice preview on this device. Check audio output and update the bundled TWR engine.";
type Preview = (
  lang: ReplyLanguage,
  render: (signal: AbortSignal) => Promise<Buffer>,
) => Promise<void>;
type Write = (line: string) => void;

export class CloudSpeaker {
  private write?: Write;
  private active?: { id: number; abort: AbortController };
  private lastProblem?: string;
  private retryAfter = 0;
  private previewGeneration = 0;
  stopPreview() {
    this.previewGeneration++;
  }
  constructor(
    private store: Pick<SecureStore, "read" | "write" | "delete" | "has">,
    private send: typeof fetch = fetch,
  ) {}

  private async saved() {
    if (!this.store.has(slot)) return;
    const value = await this.store.read(slot);
    return value ? stored.parse(JSON.parse(value)) : undefined;
  }
  private async dictation() {
    if (!this.store.has(dictationSlot)) return;
    const value = await this.store.read(dictationSlot);
    return value ? dictationSettings.parse(JSON.parse(value)) : undefined;
  }
  private async key(
    provider: ReplySetup["provider"],
    source: ReplySetup["source"],
    key?: string,
  ) {
    if (source === "new") return key;
    const config =
      source === "saved" ? await this.saved() : await this.dictation();
    return config?.provider === provider ? config.key : undefined;
  }

  async handle(
    input: unknown,
    preview?: Preview,
    stop?: () => void,
  ): Promise<ReplyStatus> {
    const parsed = replyRequest.safeParse(input);
    if (!parsed.success)
      return { problem: "Check your voice selection and API key." };
    const req = parsed.data;
    try {
      if (req.action === "stop") {
        this.stopPreview();
        stop?.();
        return {};
      }
      if (req.action === "forget") {
        this.cancel();
        this.stopPreview();
        await this.store.delete(slot);
        this.lastProblem = undefined;
        this.write?.("replies off");
        return {};
      }
      if (req.action === "status") {
        const config = await this.saved();
        const dictation = (await this.dictation())?.provider;
        if (!config) return { dictation };
        const { provider, en, es, key } = config;
        return {
          enabled: { provider, en, es, source: key ? "saved" : "dictation" },
          dictation,
          problem:
            !key && dictation !== provider
              ? "The matching dictation key is missing. Using local voices."
              : this.lastProblem,
        };
      }
      const { provider, en, es, source } = req;
      const generation = this.previewGeneration;
      const key = await this.key(
        provider,
        source,
        "key" in req ? req.key : undefined,
      );
      if (!key)
        return {
          problem:
            "No matching key found. Enter a key or save one in dictation.",
        };
      if (req.action === "preview") {
        if (generation !== this.previewGeneration) return {};
        if (!preview)
          return { problem: "Stop listening before previewing a voice." };
        // The preview player can consume a rejected render and close its
        // input, then report an unrelated empty-audio error. Keep the cause.
        let problem: string | undefined;
        try {
          await preview(req.lang, async (signal) => {
            const chunks: Buffer[] = [];
            const abort = new AbortController();
            signal.addEventListener("abort", () => abort.abort(), {
              once: true,
            });
            if (generation !== this.previewGeneration)
              throw new Error("Stopped");
            signal.throwIfAborted();
            try {
              await streamAudio(
                this.send,
                { provider, en, es, key },
                sample[req.lang],
                req.lang,
                abort,
                (chunk) => chunks.push(chunk),
              );
            } catch (error) {
              if (!signal.aborted) problem = audioProblem(error);
              throw error;
            }
            return Buffer.concat(chunks);
          });
        } catch {
          problem ??= playbackProblem;
        }
        if (generation !== this.previewGeneration) return {};
        return problem ? { problem } : {};
      }
      const linked = source === "dictation";
      await this.store.write(
        slot,
        JSON.stringify({ provider, en, es, key: linked ? undefined : key }),
      );
      this.cancel();
      this.lastProblem = undefined;
      this.retryAfter = 0;
      this.write?.("replies on");
      return {
        enabled: { provider, en, es, source: linked ? "dictation" : "saved" },
      };
    } catch {
      return {
        problem:
          "Cannot access secure storage. Unlock the system keychain or check your Linux Secret Service keyring.",
      };
    }
  }

  private cancel() {
    const active = this.active;
    this.active = undefined;
    active?.abort.abort();
    if (active) this.write?.("replies " + active.id + " fail");
  }

  /** A private channel to the bundled speaker. No renderer API accepts reply
   * text. Only fixed preview sentences may be requested through settings. */
  attach(write: Write) {
    this.write = write;
    if (this.store.has(slot)) write("replies on");
    return {
      message: (v: {
        type?: string;
        id?: unknown;
        text?: unknown;
        lang?: unknown;
      }) => {
        if (
          this.write !== write ||
          typeof v.id !== "number" ||
          !Number.isSafeInteger(v.id)
        )
          return;
        if (v.type === "reply-cancel" && v.id === this.active?.id) {
          this.active.abort.abort();
          this.active = undefined;
        }
        if (
          v.type !== "reply" ||
          typeof v.text !== "string" ||
          !v.text.trim() ||
          [...v.text].length > 300
        )
          return;
        this.cancel();
        // An outage should delay one chunk, not every sentence in a reply.
        if (Date.now() < this.retryAfter) {
          write("replies " + v.id + " fail");
          return;
        }
        const active = { id: v.id, abort: new AbortController() };
        this.active = active;
        void this.play(
          active,
          v.text,
          v.lang === "en" || v.lang === "es" ? v.lang : undefined,
          write,
        );
      },
      close: () => {
        if (this.write === write) {
          this.write = undefined;
          this.cancel();
        }
      },
    };
  }

  private async play(
    active: { id: number; abort: AbortController },
    text: string,
    lang: ReplyLanguage | undefined,
    write: Write,
  ) {
    const frame = (data: string) => {
      if (active === this.active) write("replies " + active.id + " " + data);
    };
    try {
      const saved = await this.saved();
      if (!saved) throw new Error();
      const key = saved.key ?? (await this.key(saved.provider, "dictation"));
      if (!key) throw new Error();
      await streamAudio(
        this.send,
        { ...saved, key },
        text,
        lang,
        active.abort,
        (chunk) => frame(chunk.toString("base64")),
      );
      if (this.active === active) this.lastProblem = undefined;
      frame("end");
    } catch (error) {
      if (this.active === active) {
        this.lastProblem = audioProblem(error);
        this.retryAfter = Date.now() + 30_000;
      }
      frame("fail");
    } finally {
      if (this.active === active) this.active = undefined;
    }
  }
}

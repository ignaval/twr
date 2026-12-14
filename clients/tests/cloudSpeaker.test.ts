import { describe, it, expect, vi } from "vitest";
import { CloudSpeaker, replyRequest } from "../desktop/cloudSpeaker";
import { CloudRecognizer, dictationSlot } from "../desktop/cloudRecognizer";
import { streamAudio } from "../desktop/replyAudio";
import { providers, type SpeechProvider } from "../shared/cloudSpeech";
import { replyVoices } from "../shared/replySpeech";

const key = "synthetic-credential-12345";
const pcm = Buffer.from([1, 2, 3, 4]);
const reply = {
  type: "reply",
  id: 1,
  text: "El cambio está listo.",
  lang: "es",
};
function setup(provider: SpeechProvider = "scribe") {
  const [en, es] = Object.keys(replyVoices[provider]);
  return { action: "enable", provider, en, es, source: "new", key } as const;
}
function response(data = pcm) {
  return new Response(new Uint8Array(data), {
    headers: { "Content-Type": "audio/pcm" },
  });
}
function fixture() {
  const values = new Map<string, string>();
  const store = {
    has: (k: string) => values.has(k),
    read: async (k: string) => values.get(k) ?? null,
    write: async (k: string, v: string) => {
      values.set(k, v);
    },
    delete: async (k: string) => {
      values.delete(k);
    },
  };
  const send = vi.fn<typeof fetch>(async () => response());
  const speaker = new CloudSpeaker(store, send);
  const dictation = new CloudRecognizer(store, send);
  const lines: string[] = [];
  const session = speaker.attach((line) => lines.push(line));
  return { speaker, session, send, lines, values, dictation };
}

describe("desktop cloud replies", () => {
  it("requires separate consent and never copies or returns a linked dictation key", async () => {
    const { speaker, session, send, lines, values, dictation } = fixture();
    await dictation.handle({ action: "enable", provider: "scribe", key });
    expect(lines).toEqual([]);
    expect(await speaker.handle({ action: "status" })).toEqual({
      dictation: "scribe",
    });
    session.message(reply);
    await vi.waitFor(() => expect(lines).toContain("replies 1 fail"));
    expect(send).not.toHaveBeenCalled();
    const { provider, en, es } = setup();
    const linked = { action: "enable", provider, en, es, source: "dictation" };
    const result = await speaker.handle(linked);
    expect(result.enabled?.source).toBe("dictation");
    expect(JSON.stringify(result)).not.toContain(key);
    expect(values.get("spoken-replies")).not.toContain(key);
    session.message({ ...reply, id: 2 });
    await vi.waitFor(() => expect(lines).toContain("replies 2 end"));
    expect(send).toHaveBeenCalledTimes(1);
    await dictation.handle({
      action: "enable",
      provider: "grok",
      key: "new-credential-555",
    });
    session.message({ ...reply, id: 3 });
    await vi.waitFor(() => expect(lines).toContain("replies 3 fail"));
    expect(send).toHaveBeenCalledTimes(1);
    await speaker.handle({ action: "forget" });
    expect(values.size).toBe(1);
    expect(values.has(dictationSlot)).toBe(true);
    expect(lines.at(-1)).toBe("replies off");
  });

  it.each(providers)(
    "streams only the selected %s reply voice using a fixed endpoint",
    async (provider) => {
      const { speaker, session, send, lines } = fixture();
      const choice = setup(provider);
      const result = await speaker.handle(choice);
      expect(result.problem).toBeUndefined();
      expect(
        JSON.stringify(await speaker.handle({ action: "status" })),
      ).not.toContain(key);
      expect(send).not.toHaveBeenCalled();
      if (provider === "gemini") {
        const event =
          "event: step.delta\r\ndata: " +
          JSON.stringify({
            event_type: "step.delta",
            delta: { type: "audio", data: pcm.toString("base64") },
          }) +
          "\r\n\r\n";
        send.mockImplementationOnce(
          async () =>
            new Response(
              new ReadableStream({
                start(c) {
                  for (const byte of Buffer.from(event))
                    c.enqueue(new Uint8Array([byte]));
                  c.close();
                },
              }),
              {
                headers: { "content-type": "text/event-stream; charset=utf-8" },
              },
            ),
        );
      }
      const message = { ...reply, workspace: "private-workspace" };
      session.message(message);
      await vi.waitFor(() => expect(lines).toContain("replies 1 end"));
      expect(lines).toEqual([
        "replies on",
        "replies 1 AQIDBA==",
        "replies 1 end",
      ]);
      expect(send).toHaveBeenCalledTimes(1);
      const [url, init] = send.mock.calls[0];
      expect(init).toMatchObject({
        method: "POST",
        redirect: "error",
        credentials: "omit",
      });
      expect(JSON.stringify(init!.headers)).toContain(key);
      expect(String(init!.body)).toContain(reply.text);
      expect(String(init!.body)).not.toContain("private-workspace");
      expect(String(init!.body)).not.toContain(key);
      const body = JSON.parse(String(init!.body));
      if (provider === "scribe") {
        expect(url).toBe(
          "https://api.elevenlabs.io/v1/text-to-speech/" +
            choice.es +
            "/stream?output_format=pcm_24000",
        );
        expect(body).toMatchObject({
          model_id: "eleven_flash_v2_5",
          language_code: "es",
        });
      } else if (provider === "grok") {
        expect(url).toBe("https://api.x.ai/v1/tts");
        expect(body).toMatchObject({
          language: "es",
          voice_id: choice.es,
          output_format: { codec: "pcm", sample_rate: 24000 },
        });
      } else {
        expect(url).toBe(
          "https://generativelanguage.googleapis.com/v1beta/interactions",
        );
        expect(body).toMatchObject({
          store: false,
          stream: true,
          generation_config: { speech_config: [{ voice: choice.es }] },
        });
      }
    },
  );
  it("streams before EOF, stops the fetch and ignores stale chunks", async () => {
    const { speaker, session, send, lines } = fixture();
    await speaker.handle(setup());
    let controller!: ReadableStreamDefaultController<Uint8Array>;
    send.mockImplementationOnce(
      async () =>
        new Response(
          new ReadableStream<Uint8Array>({
            start(c) {
              controller = c;
              c.enqueue(new Uint8Array(1));
              c.enqueue(new Uint8Array(2399));
            },
          }),
          { headers: { "content-type": "application/octet-stream" } },
        ),
    );
    session.message(reply);
    await vi.waitFor(() => expect(lines).toHaveLength(2));
    session.message({ type: "reply-cancel", id: 1 });
    expect(send.mock.calls[0][1]?.signal?.aborted).toBe(true);
    controller.close();
    session.message({ ...reply, id: 2 });
    await vi.waitFor(() => expect(lines).toContain("replies 2 end"));
    expect(lines).not.toContain("replies 1 end");
    expect(lines).not.toContain("replies 1 fail");
    session.close();
    session.message({ ...reply, id: 3 });
    expect(send).toHaveBeenCalledTimes(2);
  });
  it("fails closed on arbitrary preview text, endpoints and cross-provider voices", async () => {
    const { speaker, send, values } = fixture();
    const preview = { ...setup(), action: "preview", lang: "en" };
    for (const extra of [
      { text: "private" },
      { url: "https://example.com" },
      { en: "../" },
      { es: "Kore" },
      { source: "saved" },
      { source: "dictation" },
    ]) {
      expect(replyRequest.safeParse({ ...preview, ...extra }).success).toBe(
        false,
      );
    }
    expect((await speaker.handle(preview)).problem).toBeTruthy();
    expect(send).not.toHaveBeenCalled();
    expect(
      await speaker.handle(preview, async (lang, render) => {
        expect(lang).toBe("en");
        expect(await render(new AbortController().signal)).toEqual(pcm);
      }),
    ).toEqual({});
    expect(send.mock.calls[0][0]).toContain(preview.en);
    expect(values.size).toBe(0);
  });
  it("rejects quota errors, invalid media, truncated audio and empty responses without leaking diagnostics", async () => {
    const { speaker, session, send, lines } = fixture();
    await speaker.handle(setup());
    const bad = [
      new Response(key, { status: 429 }),
      new Response(key),
      response(Buffer.alloc(1)),
      response(Buffer.alloc(0)),
    ];
    for (const [i, value] of bad.entries()) {
      await speaker.handle(setup());
      send.mockResolvedValueOnce(value);
      session.message({ ...reply, id: i });
      await vi.waitFor(() => expect(lines).toContain("replies " + i + " fail"));
    }
    expect(lines.join(" ")).not.toContain(key);
    expect(
      JSON.stringify(await speaker.handle({ action: "status" })),
    ).not.toContain(key);
    session.message({ ...reply, id: 10 });
    expect(lines.at(-1)).toBe("replies 10 fail");
    expect(send).toHaveBeenCalledTimes(4);
  });
  it("cancels a preview even when it is still loading the key", async () => {
    const { speaker, send } = fixture();
    await speaker.handle(setup());
    const { provider, en, es } = setup();
    const preview = vi.fn(async () => {});
    const pending = speaker.handle(
      { action: "preview", lang: "en", provider, en, es, source: "saved" },
      preview,
    );
    await speaker.handle({ action: "stop" });
    await pending;
    expect(preview).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
  });
  it.each([
    [
      402,
      { code: "paid_plan_required", status: "payment_required" },
      "paid plan",
    ],
    [401, { status: "quota_exceeded" }, "credits"],
    [403, { code: "missing_permissions" }, "permission"],
    [404, { code: "voice_not_found" }, "voice is unavailable"],
    [429, { code: "concurrent_limit_exceeded" }, "rate limiting"],
    [503, { code: key }, "temporarily unavailable"],
  ] as const)(
    "preserves a safe HTTP %i diagnosis across native preview errors and playback fallback",
    async (status, detail, expected) => {
      const { speaker, send, session, lines } = fixture();
      send.mockImplementation(async () =>
        Response.json({ detail: { ...detail, message: key } }, { status }),
      );
      const result = await speaker.handle(
        { ...setup(), action: "preview", lang: "en" },
        async (_lang, render) => {
          await render(new AbortController().signal).catch(() => {});
          throw new Error("empty audio: " + key);
        },
      );
      expect(result.problem).toContain(expected);
      expect(result.problem).toContain("HTTP " + status);
      expect(result.problem).not.toContain(key);
      await speaker.handle(setup());
      session.message(reply);
      await vi.waitFor(() => expect(lines).toContain("replies 1 fail"));
      expect((await speaker.handle({ action: "status" })).problem).toEqual(
        result.problem,
      );
    },
  );
  it("distinguishes local playback errors from provider errors", async () => {
    const { speaker } = fixture();
    const result = await speaker.handle(
      { ...setup(), action: "preview", lang: "es" },
      async (_lang, render) => {
        await render(new AbortController().signal);
        throw new Error(key);
      },
    );
    expect(result.problem).toContain("audio output");
    expect(result.problem).not.toContain(key);
  });
  it("accepts a My Voices ID only for ElevenLabs and only as one path segment", async () => {
    const { speaker, send } = fixture();
    const id = "aB345678901234567890";
    const request = { ...setup(), es: id };
    for (const invalid of [
      "../" + id,
      id + "?",
      id + " ",
      id.slice(1),
      "a".repeat(19) + "/",
    ]) {
      expect(replyRequest.safeParse({ ...request, es: invalid }).success).toBe(
        false,
      );
    }
    expect(replyRequest.safeParse({ ...setup("gemini"), es: id }).success).toBe(
      false,
    );
    expect((await speaker.handle(request)).enabled?.es).toBe(id);
    expect((await speaker.handle({ action: "status" })).enabled?.es).toBe(id);
    await speaker.handle(
      { ...request, action: "preview", lang: "es" },
      async (_lang, render) => {
        await render(new AbortController().signal);
      },
    );
    expect(send.mock.calls[0][0]).toBe(
      "https://api.elevenlabs.io/v1/text-to-speech/" +
        id +
        "/stream?output_format=pcm_24000",
    );
  });
  it("bounds the wait for a provider", async () => {
    const send: typeof fetch = async (_url, init) =>
      new Promise((_resolve, reject) =>
        init!.signal!.addEventListener("abort", () =>
          reject(new Error("timeout")),
        ),
      );
    await expect(
      streamAudio(
        send,
        setup(),
        reply.text,
        "es",
        new AbortController(),
        () => {},
        5,
      ),
    ).rejects.toThrow("timed out");
  });
});

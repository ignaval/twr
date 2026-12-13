import type { ReplyChoice, ReplyLanguage } from "../shared/replySpeech";

export type Credentials = ReplyChoice & { key: string };
const limit = 48000 * 60;

function request(
  { provider, key, en, es }: Credentials,
  text: string,
  lang?: ReplyLanguage,
) {
  const voice = lang === "es" ? es : en;
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
  };
  switch (provider) {
    case "scribe":
      headers["xi-api-key"] = key;
      return {
        url:
          "https://api.elevenlabs.io/v1/text-to-speech/" +
          encodeURIComponent(voice) +
          "/stream?output_format=pcm_24000",
        headers,
        body: { model_id: "eleven_flash_v2_5", text, language_code: lang },
      };
    case "grok":
      headers.Authorization = "Bearer " + key;
      return {
        url: "https://api.x.ai/v1/tts",
        headers,
        body: {
          text,
          voice_id: voice,
          language: lang ?? "auto",
          output_format: { codec: "pcm", sample_rate: 24000 },
        },
      };
    case "gemini":
      headers["x-goog-api-key"] = key;
      return {
        url: "https://generativelanguage.googleapis.com/v1beta/interactions",
        headers,
        body: {
          model: "gemini-3.8-flash-tts",
          store: false,
          stream: true,
          input: [{ type: "user_input", content: [{ type: "text", text }] }],
          response_format: { type: "audio" },
          generation_config: { speech_config: [{ voice }] },
        },
      };
  }
}

// Gemini wraps base64 audio in server-sent events. A network read may split
// either a UTF-8 character or an event, or contain several complete events.
async function* audio(response: Response, events: boolean) {
  const type = response.headers
    .get("content-type")
    ?.split(";")[0]
    .trim()
    .toLowerCase();
  if (
    !response.ok ||
    !response.body ||
    !type ||
    (events
      ? type !== "text/event-stream"
      : ![
          "audio/pcm",
          "audio/l16",
          "application/octet-stream",
          "audio/x-pcm",
        ].includes(type))
  )
    throw new Error("Invalid audio response");
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let bytes = 0,
    buffer = "";
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      bytes += value.byteLength;
      if (bytes > limit * 2) throw new Error("Oversize response");
      if (!events) {
        yield Buffer.from(value);
        continue;
      }
      buffer += decoder.decode(value, { stream: true });
      let match;
      while ((match = /\r?\n\r?\n/.exec(buffer))) {
        const event = buffer.slice(0, match.index);
        buffer = buffer.slice(match.index + match[0].length);
        const data = event
          .split(/\r?\n/)
          .filter((l) => l.startsWith("data:"))
          .map((l) => l.slice(5).trimStart())
          .join("\n");
        if (!data || data === "[DONE]") continue;
        const item = JSON.parse(data);
        if (
          item.error ||
          item.event_type === "error" ||
          item.event_type === "interaction.failed"
        )
          throw new Error("Speech failed");
        if (item.event_type !== "step.delta" || item.delta?.type !== "audio")
          continue;
        if (
          typeof item.delta.data !== "string" ||
          !/^[A-Za-z0-9+/]+={0,2}$/.test(item.delta.data)
        )
          throw new Error("Invalid audio event");
        yield Buffer.from(item.delta.data, "base64");
      }
    }
    if (buffer.trim()) throw new Error("Incomplete event");
  } finally {
    await reader.cancel().catch(() => {});
  }
}

/** Each write contains whole mono PCM16 samples. Coalesce small packets and
 * bound the total duration and time spent waiting for any one response. */
export async function streamAudio(
  send: typeof fetch,
  config: Credentials,
  text: string,
  lang: ReplyLanguage | undefined,
  abort: AbortController,
  write: (chunk: Buffer) => void,
  timeout = 8000,
) {
  const { url, headers, body } = request(config, text, lang);
  const expire = () => abort.abort();
  let timer = setTimeout(expire, timeout);
  const deadline = setTimeout(expire, 30000);
  try {
    abort.signal.throwIfAborted();
    const response = await send(url, {
      method: "POST",
      headers,
      body: JSON.stringify(body),
      redirect: "error",
      credentials: "omit",
      signal: abort.signal,
    });
    let carry = Buffer.alloc(0),
      total = 0;
    for await (const bytes of audio(response, config.provider === "gemini")) {
      abort.signal.throwIfAborted();
      total += bytes.length;
      if (total > limit) throw new Error("Oversize audio");
      const chunk = Buffer.concat([carry, bytes]);
      let i = 0;
      for (; i + 2400 <= chunk.length; i += 2400)
        write(chunk.subarray(i, i + 2400));
      carry = chunk.subarray(i);
      if (i) {
        clearTimeout(timer);
        timer = setTimeout(expire, timeout);
      }
    }
    abort.signal.throwIfAborted();
    if (!total || total % 2) throw new Error("Invalid audio");
    if (carry.length) write(carry);
  } catch (error) {
    abort.abort();
    throw error;
  } finally {
    clearTimeout(timer);
    clearTimeout(deadline);
  }
}

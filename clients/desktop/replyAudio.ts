import type { ReplyChoice, ReplyLanguage } from "../shared/replySpeech";

export type Credentials = ReplyChoice & { key: string };
const limit = 48000 * 60;

// Only fixed, locally authored messages can cross IPC. Provider bodies, URLs,
// exception messages and headers can contain credentials or private text.
class AudioProblem extends Error {}
function invalidAudio() {
  return new AudioProblem(
    "The voice provider returned incomplete or invalid audio. Try again.",
  );
}
export function audioProblem(error: unknown) {
  return error instanceof AudioProblem
    ? error.message
    : "Could not reach the voice provider. Check your connection and try again.";
}

async function errorCode(response: Response) {
  const reader = response.body?.getReader();
  if (!reader) return;
  try {
    let data = Buffer.alloc(0);
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (data.length + value.length > 16384) return;
      data = Buffer.concat([data, value]);
    }
    const body = JSON.parse(data.toString("utf8"));
    return (
      body?.detail?.code ??
      body?.detail?.status ??
      body?.error?.status ??
      body?.error?.code
    );
  } catch {
    return;
  } finally {
    await reader.cancel().catch(() => {});
  }
}

async function rejected(response: Response) {
  const code = await errorCode(response);
  const status = response.status;
  const problem = (message: string) =>
    new AudioProblem(message + " (HTTP " + status + ")");
  switch (code) {
    case "missing_permissions":
    case "insufficient_permissions":
      return problem(
        "The API key lacks permission to generate speech. Enable Text to Speech on the selected key.",
      );
    case "invalid_api_key":
    case "missing_api_key":
      return problem(
        "The provider rejected this API key. Check the key selected for cloud replies.",
      );
    case "voice_not_found":
    case "voice_not_available":
    case "voice_access_denied":
      return problem(
        "This voice is unavailable to your account. Choose a different voice or check your voice library.",
      );
    case "model_not_found":
    case "model_not_available":
      return problem(
        "This speech model is unavailable to your account. Check model access or try another provider.",
      );
    case "subscription_required":
    case "paid_plan_required":
    case "payment_required":
      return problem(
        "The provider requires a paid plan for this voice or feature. Choose a voice included in your API plan or switch providers.",
      );
    case "quota_exceeded":
    case "insufficient_credits":
    case "credit_balance_too_low":
    case "RESOURCE_EXHAUSTED":
      return problem(
        "The provider reports a usage limit. Check available API credits and key limits.",
      );
    case "rate_limit_exceeded":
    case "concurrent_limit_exceeded":
      return problem(
        "The voice provider is rate limiting requests. Try again shortly.",
      );
  }
  if (status === 401 || status === 403)
    return problem(
      "The provider denied access. Check your selected key, voice access and API plan.",
    );
  if (status === 402 || status === 429)
    return problem("Check API billing, quota and request limits.");
  if (status === 404)
    return problem(
      "The provider could not find this voice or model. Try another voice.",
    );
  if (status >= 500)
    return problem(
      "The voice service is temporarily unavailable. Try again shortly.",
    );
  return problem(
    "The voice provider rejected the speech request. Try another voice.",
  );
}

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
    throw new AudioProblem(
      "The provider returned an unsupported audio format. Try another voice or provider.",
    );
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let bytes = 0,
    buffer = "";
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      bytes += value.byteLength;
      if (bytes > limit * 2) throw invalidAudio();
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
        let item;
        try {
          item = JSON.parse(data);
        } catch {
          throw invalidAudio();
        }
        if (!item || typeof item !== "object") throw invalidAudio();
        if (
          item.error ||
          item.event_type === "error" ||
          item.event_type === "interaction.failed"
        )
          throw invalidAudio();
        if (item.event_type !== "step.delta" || item.delta?.type !== "audio")
          continue;
        if (
          typeof item.delta.data !== "string" ||
          !/^[A-Za-z0-9+/]+={0,2}$/.test(item.delta.data)
        )
          throw invalidAudio();
        yield Buffer.from(item.delta.data, "base64");
      }
    }
    if (buffer.trim()) throw invalidAudio();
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
  let timedOut = false;
  const expire = () => {
    timedOut = true;
    abort.abort();
  };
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
    if (!response.ok) throw await rejected(response);
    let carry = Buffer.alloc(0),
      total = 0;
    for await (const bytes of audio(response, config.provider === "gemini")) {
      abort.signal.throwIfAborted();
      total += bytes.length;
      if (total > limit) throw invalidAudio();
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
    if (!total || total % 2) throw invalidAudio();
    if (carry.length) write(carry);
  } catch (error) {
    abort.abort();
    if (timedOut)
      throw new AudioProblem(
        "The voice request timed out. Check your connection and try again.",
      );
    throw error;
  } finally {
    clearTimeout(timer);
    clearTimeout(deadline);
  }
}

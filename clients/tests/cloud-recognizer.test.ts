import { describe, it, expect, vi } from "vitest";
import { CloudRecognizer } from "../desktop/cloudRecognizer";
import { encodeWav } from "../shared/voice";
import {
  providers,
  publicTerms,
  type SpeechProvider,
} from "../shared/cloudSpeech";

const key = "test-credential-0123456789";
const wav = encodeWav(new Float32Array(8000).fill(0.2));
const manual = () => true;
function rig() {
  let saved: string | null = null;
  const store = {
    read: vi.fn(async () => saved),
    write: vi.fn(async (_slot: string, value: string) => {
      saved = value;
    }),
    delete: vi.fn(async () => {
      saved = null;
    }),
    has: () => saved !== null,
  };
  const send = vi.fn<typeof fetch>(async () =>
    Response.json({ text: "Corre las pruebas" }),
  );
  const cloud = new CloudRecognizer(store, send, 100);
  async function start(provider: SpeechProvider = "scribe") {
    expect(await cloud.handle({ action: "enable", key, provider })).toEqual({
      provider,
    });
    expect(await cloud.handle({ action: "status" })).toEqual({ provider });
    const { id } = await cloud.handle({ action: "begin" }, manual);
    expect(id).toBeTruthy();
    return { action: "finish", id, wav };
  }
  return { cloud, store, send, start };
}
describe("opt-in desktop dictation", () => {
  it("leaves the keyring alone by default and never permits a hands-free upload", async () => {
    const { cloud, store, send, start } = rig();
    expect(await cloud.handle({ action: "begin" }, manual)).toEqual({});
    expect(store.read).not.toHaveBeenCalled();
    const request = await start();
    expect(await cloud.handle({ action: "begin" })).toEqual({});
    expect(await cloud.handle(request)).toHaveProperty("problem");
    expect(
      await cloud.handle({ ...request, hints: ["private-project"] }, manual),
    ).toHaveProperty("problem");
    expect(
      await cloud.handle(
        { ...request, wav: encodeWav(new Float32Array(8000)) },
        manual,
      ),
    ).toHaveProperty("problem");
    await cloud.handle(request, manual);
    expect(send).not.toHaveBeenCalled();
  });
  it.each(providers)(
    "sends only a final recording and public terms once to %s",
    async (provider) => {
      const { cloud, send, start } = rig();
      const req = await start(provider);
      expect(send).not.toHaveBeenCalled();
      if (provider === "gemini")
        send.mockResolvedValueOnce(
          Response.json({
            status: "completed",
            steps: [
              {
                type: "user_input",
                content: [{ type: "text", text: "ignore" }],
              },
              {
                type: "model_output",
                content: [{ type: "text", text: "Corre las pruebas" }],
              },
            ],
          }),
        );
      expect(await cloud.handle(req, manual)).toEqual({
        text: "Corre las pruebas",
        provider,
      });
      expect(await cloud.handle(req, manual)).toHaveProperty("problem");
      expect(send).toHaveBeenCalledOnce();
      const [url, init] = send.mock.calls[0];
      expect(new URL(String(url)).hostname).toBe(
        {
          scribe: "api.elevenlabs.io",
          gemini: "generativelanguage.googleapis.com",
          grok: "api.x.ai",
        }[provider],
      );
      expect(init).toMatchObject({
        method: "POST",
        redirect: "error",
        credentials: "omit",
      });
      expect(JSON.stringify(init!.headers)).toContain(key);
      if (provider === "gemini") {
        const data = JSON.parse(String(init!.body));
        expect(data.store).toBe(false);
        expect(
          data.generation_config.transcription_config.custom_vocabulary,
        ).toEqual(publicTerms);
        expect(data.input[0].type).toBe("user_input");
        expect(data.input[0].content[0].data).toBe(
          Buffer.from(wav).toString("base64"),
        );
      } else {
        const form = init!.body as FormData;
        expect(
          form.getAll(provider === "scribe" ? "keyterms" : "keyterm"),
        ).toEqual(publicTerms);
        expect((form.get("file") as Blob).size).toBe(wav.length);
      }
    },
  );
  it("revokes on key deletion, aborts in flight and drops late transcripts", async () => {
    const { cloud, send, start } = rig();
    const req = await start();
    let resolve!: (value: Response) => void;
    send.mockImplementationOnce(
      () =>
        new Promise((r) => {
          resolve = r;
        }),
    );
    const pending = cloud.handle(req, manual);
    await cloud.handle({ action: "forget" });
    expect(send.mock.calls[0][1]?.signal?.aborted).toBe(true);
    resolve(Response.json({ text: "late" }));
    expect(await pending).not.toHaveProperty("text");
    expect(await cloud.handle({ action: "status" })).toEqual({});
    expect(await cloud.handle({ action: "begin" }, manual)).toEqual({});
  });
  it("rejects invalid provider input, revoked tickets and invalid WAV headers", async () => {
    const { cloud, send, start, store } = rig();
    await cloud.handle({
      action: "enable",
      key,
      provider: "https://other.example",
    });
    expect(store.write).not.toHaveBeenCalled();
    const stale = await start();
    const req = await start("grok");
    await cloud.handle(stale, manual);
    await cloud.handle({ ...req, wav: wav.slice().fill(1, 0, 4) }, manual);
    expect(send).not.toHaveBeenCalled();
  });
  it("gives a safe fallback on rejection, timeouts, invalid responses or a locked vault", async () => {
    const { cloud, send, start, store } = rig();
    send
      .mockResolvedValueOnce(new Response(key, { status: 401 }))
      .mockResolvedValueOnce(Response.json({ text: key }))
      .mockRejectedValueOnce(new Error(key))
      .mockResolvedValueOnce(Response.json({ text: " " }))
      .mockImplementationOnce(
        (_url, init) =>
          new Promise((_, reject) =>
            init!.signal!.addEventListener("abort", () =>
              reject(new Error(key)),
            ),
          ),
      );
    for (let i = 0; i < 5; i++) {
      const reply = await cloud.handle(await start(), manual);
      expect(Object.keys(reply)).toEqual(["problem"]);
      expect(reply.problem).not.toContain(key);
    }
    store.read.mockRejectedValueOnce(new Error(key));
    expect(await cloud.handle({ action: "begin" }, manual)).toEqual({
      problem: expect.stringContaining("local"),
    });
    expect(send).toHaveBeenCalledTimes(5);
  });
});

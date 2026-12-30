// Settings › Voice › Cloud replies, mounted against the desktop's real CloudSpeaker and
// an in-memory secure store. No request leaves the test: `send` is a stub.
import { describe, it, expect, vi } from "vitest";
import { FakeEvent, installFakeDOM, type FakeElement } from "./fake-dom";
import { CloudSpeaker } from "../desktop/cloudSpeaker";
import { CloudRecognizer } from "../desktop/cloudRecognizer";
import type { SpeechProvider } from "../shared/cloudSpeech";
import type { ReplyAPI } from "../shared/replySpeech";

const pcm = Buffer.from([1, 2, 3, 4]);
const sse =
  "data: " +
  JSON.stringify({
    event_type: "step.delta",
    delta: { type: "audio", data: pcm.toString("base64") },
  }) +
  "\n\n";

function backend() {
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
  const send = vi.fn<typeof fetch>(async (url) =>
    String(url).includes("googleapis")
      ? new Response(sse, { headers: { "Content-Type": "text/event-stream" } })
      : new Response(new Uint8Array(pcm), {
          headers: { "Content-Type": "audio/pcm" },
        }),
  );
  const speaker = new CloudSpeaker(store, send);
  const dictation = new CloudRecognizer(store, send);
  const calls: unknown[] = [];
  // As over IPC: a structured clone of the request.
  const api: ReplyAPI = (req) => {
    const copy = JSON.parse(JSON.stringify(req));
    calls.push(copy);
    return speaker.handle(copy);
  };
  return { api, speaker, dictation, send, values, calls };
}

/** Mounts the panel as Settings does on the desktop: `window.twr` is a proxy that hands
 * out a new wrapper function on each read, so every Settings render passes a new `api`. */
async function mount(api: ReplyAPI) {
  vi.resetModules();
  const document = installFakeDOM();
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
  const { act, createElement: h } = await import("react");
  const { createRoot } = await import("react-dom/client");
  const { CloudReplies } = await import("../shared/CloudReplies");
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container as unknown as Element);
  const render = () =>
    act(async () => root.render(h(CloudReplies, { api: (req) => api(req) })));
  await render();
  const settle = () => act(async () => new Promise((r) => setTimeout(r, 0)));
  await settle();
  const find = (label: string) => {
    const found = document
      .querySelectorAll("label")
      .find((l: FakeElement) => l.textContent.startsWith(label));
    const control = found?.querySelector("select, input") as any;
    if (control?.localName !== "select") return control;
    // What react-dom marked selected: the fake DOM keeps no select value of its own.
    const picked = control.options.find((o: any) => o.selected);
    return { ...control, value: picked?.value ?? "", control };
  };
  const choose = async (label: string, value: string) => {
    await act(async () => {
      const { control } = find(label);
      control.value = value;
      control.dispatchEvent(new FakeEvent("change", { bubbles: true }));
    });
    await settle();
  };
  const type = async (label: string, value: string) => {
    await act(async () => {
      const control = find(label);
      control.value = value;
      control.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    });
    await settle();
  };
  const button = (text: string) =>
    document
      .querySelectorAll("button")
      .find((b: FakeElement) => b.textContent.startsWith(text)) as any;
  const click = async (text: string) => {
    await act(async () => {
      button(text).dispatchEvent(
        new FakeEvent("click", { bubbles: true, cancelable: true, button: 0 }),
      );
    });
    await settle();
  };
  const status = () =>
    document.querySelector("[role=status]")?.textContent ?? "";
  const alert = () => document.querySelector("[role=alert]")?.textContent;
  return {
    /** Settings re-renders, as it does on hub events. */
    rerender: async () => {
      await render();
      await settle();
    },
    find,
    choose,
    type,
    click,
    button,
    status,
    alert,
    unmount: () => act(async () => root.unmount()),
  };
}

const labels = { gemini: "Gemini 3.8 Flash TTS", grok: "Grok Voice" } as const;
const voices = { gemini: ["Kore", "Puck"], grok: ["ara", "eve"] } as const;

describe.each(["gemini", "grok"] as const)(
  "cloud replies with %s",
  (provider) => {
    const key =
      provider === "gemini"
        ? "AIzaSy-synthetic-key-123"
        : "xai-synthetic-key-123";

    it("enables with a new key, keeps the provider after reload and plays with it", async () => {
      const b = backend();
      // An earlier ElevenLabs choice must not win over the new one.
      await b.speaker.handle({
        action: "enable",
        provider: "scribe",
        en: "OZ0L6eISlOejga3XjDFt",
        es: "OZ0L6eISlOejga3XjDFt",
        source: "new",
        key: "eleven-synthetic-key-1",
      });
      const ui = await mount(b.api);
      expect(ui.status()).toBe("ElevenLabs Flash v2.5");
      await ui.choose("Voice provider", provider);
      await ui.rerender();
      expect(ui.find("Voice provider").value).toBe(provider);
      // No saved or dictation key for this provider: only a new key can be entered.
      expect(ui.find("API key")).toBeUndefined();
      await ui.type(labels[provider] + " API key", key);
      await ui.choose("Spanish voice", voices[provider][1]);
      await ui.rerender();
      expect(ui.find("Voice provider").value).toBe(provider);
      expect(ui.find(labels[provider] + " API key").value).toBe(key);
      await ui.click("Save cloud voices");
      expect(ui.alert()).toBeUndefined();
      expect(ui.status()).toBe(labels[provider]);
      expect(ui.find("Voice provider").value).toBe(provider);
      expect(JSON.parse(b.values.get("spoken-replies")!)).toMatchObject({
        provider,
        en: voices[provider][0],
        es: voices[provider][1],
        key,
      });
      await ui.unmount();

      const again = await mount(b.api);
      expect(again.status()).toBe(labels[provider]);
      expect(again.find("Voice provider").value).toBe(provider);
      expect(again.find("Spanish voice").value).toBe(voices[provider][1]);
      expect(again.find("API key").value).toBe("saved");
      // Saving again with the saved key keeps the provider.
      await again.click("Save cloud voices");
      expect(again.alert()).toBeUndefined();
      expect(again.find("Voice provider").value).toBe(provider);
      expect(JSON.parse(b.values.get("spoken-replies")!).provider).toBe(
        provider,
      );
      await again.unmount();

      const lines: string[] = [];
      const session = b.speaker.attach((l) => lines.push(l));
      b.send.mockClear();
      session.message({ type: "reply", id: 7, text: "Hola.", lang: "es" });
      await vi.waitFor(() => expect(lines).toContain("replies 7 end"));
      const [url, init] = b.send.mock.calls[0];
      expect(String(url)).toContain(
        provider === "gemini"
          ? "generativelanguage.googleapis.com"
          : "api.x.ai",
      );
      expect(String(init?.body)).toContain(voices[provider][1]);
    });

    it("enables with the matching dictation key and keeps it after reload", async () => {
      const b = backend();
      await b.dictation.handle({ action: "enable", provider, key });
      const ui = await mount(b.api);
      expect(ui.status()).toBe("Off");
      await ui.choose("Voice provider", provider);
      await ui.choose("API key", "dictation");
      await ui.rerender();
      expect(ui.find("Voice provider").value).toBe(provider);
      expect(ui.find("API key").value).toBe("dictation");
      await ui.click("Enable cloud replies");
      expect(ui.alert()).toBeUndefined();
      expect(ui.status()).toBe(labels[provider]);
      expect(ui.find("Voice provider").value).toBe(provider);
      const saved = JSON.parse(b.values.get("spoken-replies")!);
      expect(saved).toEqual({
        provider,
        en: voices[provider][0],
        es: voices[provider][0],
      });
      await ui.unmount();
      const again = await mount(b.api);
      expect(again.find("Voice provider").value).toBe(provider);
      expect(again.find("API key").value).toBe("dictation");
      // A dictation change elsewhere in Settings refreshes status, not the choice.
      await b.dictation.handle({ action: "enable", provider, key });
      window.dispatchEvent(new FakeEvent("cloud-dictation-changed") as any);
      await again.choose("English voice", voices[provider][1]);
      expect(again.find("Voice provider").value).toBe(provider);
      await again.unmount();
    });
  },
);

describe("cloud replies provider choice", () => {
  it.each(["gemini", "grok"] as SpeechProvider[])(
    "keeps %s selected while a key is typed and status refreshes",
    async (provider) => {
      const b = backend();
      const ui = await mount(b.api);
      await ui.choose("Voice provider", provider);
      window.dispatchEvent(new FakeEvent("cloud-dictation-changed") as any);
      await ui.rerender();
      await ui.type(
        labels[provider as "gemini" | "grok"] + " API key",
        "synthetic-key-12345",
      );
      expect(ui.find("Voice provider").value).toBe(provider);
      await ui.unmount();
    },
  );
});

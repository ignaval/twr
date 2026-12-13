import { useState, useEffect } from "react";
import {
  providers,
  cloudLabels,
  publicTerms,
  type SpeechProvider,
  type CloudAPI,
  type CloudRequest,
} from "./cloudSpeech";

const scores = { scribe: 69, gemini: 66, grok: 64 };
const consoles = {
  scribe: "ElevenLabs under Developers → API Keys",
  gemini: "Google AI Studio under API keys",
  grok: "the xAI Console under API Keys",
};

export function CloudDictation({
  api,
  disabled,
  local = true,
}: {
  api: CloudAPI;
  disabled?: boolean;
  local?: boolean;
}) {
  const [selected, select] = useState<SpeechProvider>("scribe");
  const [enabled, setEnabled] = useState<SpeechProvider>();
  const [key, setKey] = useState("");
  const [pending, setPending] = useState(true);
  const [unknown, setUnknown] = useState(true);
  const [problem, setProblem] = useState("");
  useEffect(() => {
    let live = true;
    setPending(true);
    api({ action: "status" })
      .then(
        (result) => {
          if (!live) return;
          setEnabled(result.provider);
          select(result.provider ?? "scribe");
          setProblem(result.problem ?? "");
          setUnknown(!!result.problem);
        },
        () => {
          if (live) setProblem("Could not load cloud settings.");
        },
      )
      .finally(() => {
        if (live) setPending(false);
      });
    return () => {
      live = false;
    };
  }, [api]);
  const blocked = pending || disabled;
  async function update(
    request: Extract<CloudRequest, { action: "forget" | "enable" }>,
  ) {
    if (blocked) return;
    if (request.action === "enable" && !/^[!-~]{12,512}$/.test(request.key)) {
      setProblem("Enter a complete API key without spaces.");
      return;
    }
    setPending(true);
    setKey("");
    setProblem("");
    try {
      const result = await api(request);
      if (result.problem) setProblem(result.problem);
      else {
        setEnabled(result.provider);
        setUnknown(false);
        window.dispatchEvent(new Event("cloud-dictation-changed"));
      }
    } catch {
      setProblem(
        "Could not change cloud settings. Check your key and system keychain.",
      );
    } finally {
      setPending(false);
    }
  }
  return (
    <div
      className="row column cloud-dictation"
      role="group"
      aria-label="Cloud dictation"
    >
      <strong className="row-title">
        Cloud dictation ·{" "}
        <span role="status">
          {pending
            ? "Checking…"
            : unknown
              ? "Status unavailable"
              : enabled
                ? cloudLabels[enabled] +
                  (local ? " enabled" : " saved, inactive")
                : "Off"}
        </span>
      </strong>
      <div className="row-detail muted">
        Add your API key to improve manual dictation accuracy.{" "}
        {cloudLabels[selected]} matched{" "}
        <strong>{scores[selected]} of 78</strong> synthetic English, Spanish and
        mixed commands, compared with <strong>62</strong> for local Whisper
        Turbo. Results vary by voice and environment.
      </div>
      <label>
        Provider
        <select
          value={selected}
          disabled={blocked || !local}
          onChange={(e) => {
            select(e.target.value as SpeechProvider);
            setKey("");
          }}
        >
          {providers.map((p) => (
            <option key={p} value={p}>
              {cloudLabels[p]}
              {p === "scribe" ? " (recommended)" : ""}
            </option>
          ))}
        </select>
      </label>
      {local ? (
        <>
          <div className="row-detail muted">
            After you finish a manual recording, the selected provider receives
            the audio and a fixed vocabulary. API charges may apply, including
            vocabulary fees. Live previews and hands-free listening stay local.
            If the request fails, local recognition takes over.
          </div>
          <details className="row-detail muted">
            <summary>API key setup and privacy</summary>
            Create a speech-enabled key in {consoles[selected]}. The key is
            encrypted on this device for this app only and checked on your next
            dictation. Your provider’s data policy applies. The public
            vocabulary includes {publicTerms.join(", ")}. We don’t attach your
            saved spellings or workspace context.
          </details>
          <label>
            {cloudLabels[selected]} API key
            <input
              type="password"
              value={key}
              maxLength={513}
              placeholder={
                enabled === selected
                  ? "Enter a replacement key"
                  : "Paste API key"
              }
              disabled={blocked}
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
              onChange={(e) => setKey(e.target.value)}
            />
          </label>
        </>
      ) : (
        <div className="row-detail muted">
          Cloud dictation needs local Whisper for fallback. Check your local
          speech setup. A custom command engine handles audio independently.
        </div>
      )}
      <div style={{ display: "flex", flexWrap: "wrap", gap: 8 }}>
        {local && (
          <button
            type="button"
            className="chip"
            disabled={blocked || !key.trim()}
            onClick={() =>
              void update({
                action: "enable",
                provider: selected,
                key: key.trim(),
              })
            }
          >
            {enabled ? "Replace key and enable" : "Save key and enable"}{" "}
            {cloudLabels[selected]}
          </button>
        )}
        {(enabled || (unknown && !pending)) && (
          <button
            type="button"
            className="chip"
            disabled={blocked}
            onClick={() => void update({ action: "forget" })}
          >
            Turn off and delete key
          </button>
        )}
      </div>
      {problem && <span role="alert">{problem}</span>}
    </div>
  );
}

import { useEffect, useRef, useState } from "react";
import { providers, type SpeechProvider } from "./cloudSpeech";
import {
  replyProviders,
  replyVoices,
  validReplyVoice,
  type ReplyAPI,
  type ReplyLanguage,
  type ReplyChoice,
  type ReplySetup,
  type ReplyStatus,
} from "./replySpeech";

function defaults(provider: SpeechProvider): ReplyChoice {
  const first = Object.keys(replyVoices[provider])[0];
  return { provider, en: first, es: first };
}

export function CloudReplies({
  api,
  disabled = false,
}: {
  api: ReplyAPI;
  disabled?: boolean;
}) {
  const [enabled, setEnabled] = useState<ReplyStatus["enabled"]>();
  const [dictation, setDictation] = useState<SpeechProvider>();
  const [choice, choose] = useState(() => defaults("scribe"));
  const [source, setSource] = useState<ReplySetup["source"]>("new");
  const [key, setKey] = useState("");
  const [pending, setPending] = useState(true);
  const [preview, setPreview] = useState<ReplyLanguage>();
  const [problem, setProblem] = useState("");
  const [unknown, setUnknown] = useState(false);
  // Hosts may hand out a new `api` function on each render (the desktop's `window.twr`
  // proxy does). Status is loaded once; the saved choice never overrides one being made.
  const host = useRef(api);
  host.current = api;
  const { provider } = choice;
  const saved = enabled?.provider === provider && enabled.source === "saved";
  const linked = dictation === provider;
  const blocked = disabled || pending || !!preview;
  const usable =
    source === "new" ? !!key.trim() : source === "saved" ? saved : linked;

  useEffect(() => {
    let live = true;
    const refresh = async (initial = false) => {
      try {
        const result = await host.current({ action: "status" });
        if (!live) return;
        setDictation(result.dictation);
        setEnabled(result.enabled);
        setProblem(result.problem ?? "");
        setUnknown(!!result.problem && !result.enabled);
        if (initial && result.enabled) {
          const { provider, en, es, source } = result.enabled;
          choose({ provider, en, es });
          setSource(source);
        }
      } catch {
        if (live) {
          setUnknown(true);
          setProblem("Could not check cloud voices.");
        }
      } finally {
        if (live) setPending(false);
      }
    };
    const update = () => void refresh();
    void refresh(true);
    window.addEventListener("cloud-dictation-changed", update);
    return () => {
      live = false;
      window.removeEventListener("cloud-dictation-changed", update);
    };
  }, []);

  async function submit(
    action: "enable" | "forget" | "preview",
    lang?: ReplyLanguage,
  ) {
    if (blocked) return;
    if (
      action !== "forget" &&
      source === "new" &&
      !/^[!-~]{12,512}$/.test(key.trim())
    ) {
      setProblem("Enter a complete API key without spaces.");
      return;
    }
    setProblem("");
    if (
      action !== "forget" &&
      ![choice.en, choice.es].every((id) => validReplyVoice(provider, id))
    ) {
      setProblem(
        "Enter a 20-character voice ID from ElevenLabs My Voices for each custom voice.",
      );
      return;
    }
    if (lang) setPreview(lang);
    else setPending(true);
    const setup: ReplySetup =
      source === "new"
        ? { ...choice, source, key: key.trim() }
        : { ...choice, source };
    try {
      const result = await api(
        action === "forget"
          ? { action }
          : lang
            ? { action: "preview", lang, ...setup }
            : { action: "enable", ...setup },
      );
      if (result.problem) setProblem(result.problem);
      else if (!lang) {
        setKey("");
        setUnknown(false);
        setEnabled(result.enabled);
        setSource(result.enabled?.source ?? "new");
      }
    } catch {
      setProblem("Could not update or play the cloud voice.");
    } finally {
      setPending(false);
      setPreview(undefined);
    }
  }

  return (
    <div
      className="row column cloud-dictation"
      role="group"
      aria-label="Cloud replies"
    >
      <strong className="row-title">
        Cloud replies ·{" "}
        <span role="status">
          {pending
            ? "Checking…"
            : unknown
              ? "Status unavailable"
              : enabled
                ? replyProviders[enabled.provider]
                : "Off"}
        </span>
      </strong>
      <div className="row-detail muted">
        When enabled, the provider receives message text read aloud in this app,
        including automatic playback. Replies may contain private information.
        Provider charges and data policies apply. The local voice takes over if
        cloud audio can’t start.
      </div>
      <label>
        Voice provider
        <select
          disabled={blocked}
          value={provider}
          onChange={(e) => {
            const p = e.target.value as SpeechProvider;
            if (enabled?.provider === p) {
              choose({ provider: p, en: enabled.en, es: enabled.es });
              setSource(enabled.source);
            } else {
              choose(defaults(p));
              setSource("new");
            }
            setKey("");
            setProblem("");
          }}
        >
          {providers.map((p) => (
            <option key={p} value={p}>
              {replyProviders[p]}
            </option>
          ))}
        </select>
      </label>
      {(saved || linked || source !== "new") && (
        <label>
          API key
          <select
            disabled={blocked}
            value={source}
            onChange={(e) => {
              setSource(e.target.value as ReplySetup["source"]);
              setKey("");
            }}
          >
            <option value="new">Enter a separate key</option>
            {saved && <option value="saved">Use saved reply key</option>}
            {(linked || source === "dictation") && (
              <option value="dictation" disabled={!linked}>
                {linked
                  ? "Use this provider’s dictation key"
                  : "Dictation key missing"}
              </option>
            )}
          </select>
        </label>
      )}
      {source === "new" && (
        <label>
          {replyProviders[provider]} API key
          <input
            type="password"
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            maxLength={513}
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder="Paste a text-to-speech key"
            disabled={blocked}
          />
        </label>
      )}
      <div className="row-detail muted">
        Previews send a short sample sentence and may incur charges. Enabling
        saves your choice in this app’s encrypted storage. Dictation stays
        independent.
      </div>
      {provider === "scribe" && (
        <div className="row-detail muted">
          Voice Library access depends on your API plan. To use a voice you have
          access to, choose My Voices ID and paste its ID from ElevenLabs → My
          Voices → ⋯ → Copy voice ID.
        </div>
      )}
      {(["en", "es"] as const).map((lang) => (
        <div key={lang} style={{ display: "flex", alignItems: "end", gap: 8 }}>
          <div style={{ display: "grid", gap: 5, minWidth: 0 }}>
            <label>
              {lang === "en" ? "English" : "Spanish"} voice
              <select
                disabled={blocked}
                value={
                  Object.hasOwn(replyVoices[provider], choice[lang])
                    ? choice[lang]
                    : ""
                }
                onChange={(e) => choose({ ...choice, [lang]: e.target.value })}
              >
                {Object.entries(replyVoices[provider]).map(([v, label]) => (
                  <option value={v} key={v}>
                    {label}
                  </option>
                ))}
                {provider === "scribe" && (
                  <option value="">My Voices ID…</option>
                )}
              </select>
            </label>
            {provider === "scribe" &&
              !Object.hasOwn(replyVoices[provider], choice[lang]) && (
                <input
                  aria-label={
                    (lang === "en" ? "English" : "Spanish") +
                    " ElevenLabs voice ID"
                  }
                  disabled={blocked}
                  value={choice[lang]}
                  placeholder="20-character voice ID"
                  spellCheck={false}
                  autoComplete="off"
                  autoCapitalize="none"
                  onChange={(e) =>
                    choose({ ...choice, [lang]: e.target.value.trim() })
                  }
                />
              )}
          </div>
          {preview === lang ? (
            <button
              type="button"
              className="chip"
              onClick={() =>
                void api({ action: "stop" }).catch(() =>
                  setProblem("Could not stop preview."),
                )
              }
            >
              Stop
            </button>
          ) : (
            <button
              type="button"
              className="chip"
              disabled={blocked || !usable}
              onClick={() => void submit("preview", lang)}
            >
              Preview
            </button>
          )}
        </div>
      ))}
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
        <button
          type="button"
          className="chip"
          disabled={blocked || !usable}
          onClick={() => void submit("enable")}
        >
          {enabled ? "Save cloud voices" : "Enable cloud replies"}
        </button>
        {(enabled || unknown) && (
          <button
            type="button"
            className="chip"
            disabled={blocked}
            onClick={() => void submit("forget")}
          >
            Use local voices and forget reply key
          </button>
        )}
      </div>
      {problem && (
        <div role="alert" className="row-detail">
          {problem}
        </div>
      )}
    </div>
  );
}

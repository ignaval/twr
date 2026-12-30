import {
  SPOKEN_APPROVALS_DETAIL,
  onSpokenApprovals,
  onSpokenApprovalsProblem,
  readSpokenApprovals,
  saveSpokenApprovals,
  spokenApprovalsProblem,
} from "./spokenApprovals";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { FolderOpen, Save } from "lucide-react";
import {
  rovingIndex,
  setTerminalScreenReader,
  terminalScreenReader,
} from "./a11y";
import { AppearanceOptions } from "./AppearanceOptions";
import { AppOptions } from "./AppOptions";
import { useEditorSessions } from "./editors";
import { useHostAPI } from "./host";
import { HubStoragePanel, SpeakersPanel } from "./HubPanels";
import { LayoutOptions } from "./LayoutOptions";
import { LoopSettingsPanel } from "./LoopViews";
import { OfflineOptions } from "./OfflineOptions";
import { OrchestratorSettings } from "./OrchestratorSettings";
import { ReadAloudVoiceOptions } from "./ReadAloudVoiceOptions";
import {
  initialSettingsTab,
  saveSettingsTab,
  savedSettingsTab,
  settingsTabs,
  tabForSection,
  type Section,
  type SettingsTab,
} from "./settingsModel";
import { ThreadDefaults, type SaveContext } from "./ThreadDefaults";
import { CloudReplies } from "./CloudReplies";
import { CloudDictation } from "./CloudDictation";
import { SpeechCorrections } from "./SpeechCorrections";
import { Toggle } from "./Toggle";
import type { Json } from "./types";
import {
  dictationPreferences,
  vocabularySummary,
  type NativePhone,
  type PhoneCapabilities,
} from "./voice";
import { DataView, Spinner } from "./ui";
import "./settings.css";

type Rpc = (method: string, params?: Json) => Promise<Json>;

interface ConfigFile {
  content: string;
  hash: string;
  path: string;
  settings?: Json;
}

/** Settings, in tabs: General (this device), Agents (the orchestrator and new threads'
 * defaults), Loops, Voice and Advanced. Read aloud (`speech`) opens on Voice and Hub &
 * storage (`maintenance`) on Advanced; otherwise the tab used last on this device. */
export function Settings({
  section,
  fail,
  rpc,
  action,
  cliAction,
  canAdmin,
  canOperate = canAdmin,
  connected,
  refreshKey,
  orchestratorAccess,
  infoChanged,
}: {
  section: Section;
  canAdmin: boolean;
  /** This device may change threads (its `operate` scope): without admin, Agents shows only
   * the orchestrator's model and effort, which it may change in place. */
  canOperate?: boolean;
  connected: boolean;
  refreshKey?: number;
  orchestratorAccess?: string;
  infoChanged?: () => void;
  fail: (error: unknown) => void;
  rpc: Rpc;
  action: (id: string, initial?: Json) => void;
  cliAction: (path: string, initial?: Json) => void;
}) {
  const hostApi = useHostAPI();
  const editors = useEditorSessions();
  const ids = useId();
  // Voice: the phone's voices, or this computer's hands-free voice.
  const voicePrefs =
    !!hostApi.readAloudVoices ||
    !!hostApi.voiceStatus ||
    !!hostApi.nativeVoice?.phone;
  const tabs = settingsTabs(canAdmin, voicePrefs, canOperate);
  const [tab, setTab] = useState<SettingsTab>(() =>
    initialSettingsTab(section, savedSettingsTab(), tabs),
  );
  // Read aloud and Hub & storage open their tab each time they are chosen.
  useEffect(() => {
    const wanted = tabForSection(section);
    if (wanted && tabs.some((t) => t.id === wanted)) setTab(wanted);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [section]);
  const shown = tabs.some((t) => t.id === tab) ? tab : "general";
  const choose = (next: SettingsTab) => {
    setTab(next);
    saveSettingsTab(next);
  };
  const tabButtons = useRef<Partial<Record<SettingsTab, HTMLButtonElement>>>(
    {},
  );

  // The hub's settings (admin only): the config file, the effective configuration and what
  // the hub found installed; the orchestrator's (`orchestrator.show`) for operate too.
  const [config, setConfig] = useState<ConfigFile>();
  const [text, setText] = useState("");
  const [loaded, setLoaded] = useState<Json>();
  const [show, setShow] = useState<Json>();
  const [info, setInfo] = useState<Json>();
  const readShow = useCallback(() => {
    // An older hub has no model list: the pickers stay free text.
    void rpc("orchestrator.show")
      .then(setShow)
      .catch(() => {});
  }, [rpc]);
  useEffect(() => {
    if (!canAdmin) return;
    void hostApi
      .configRead()
      .then((c) => {
        setConfig(c);
        setText(editors.get("config")?.text ?? c.content);
      })
      .catch(fail);
    void rpc("config.show").then(setLoaded).catch(fail);
    void rpc("hub.info")
      .then(setInfo)
      .catch(() => {});
  }, [rpc, fail, canAdmin]);
  // Read again on reconnecting and when the hub's info changes (`refreshKey`): a read that
  // failed while the connection was down would otherwise leave Agents blank.
  useEffect(() => {
    if (connected && (canAdmin || canOperate)) readShow();
  }, [readShow, canAdmin, canOperate, connected, refreshKey]);
  useEffect(() => {
    if (!config || text === config.content) return;
    const listener = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", listener);
    return () => window.removeEventListener("beforeunload", listener);
  }, [text, config]);
  const reread = () =>
    void hostApi
      .configRead()
      .then((c) => {
        setConfig(c);
        if (!editors.get("config")) setText(c.content);
      })
      .catch(fail);
  const context: SaveContext = { fail, saved: reread };
  const settings = config?.settings || loaded;

  let panel;
  if (shown === "general")
    panel = (
      <>
        <section className="settings-section">
          <h2 id={`${ids}-appearance`}>Appearance</h2>
          <p>
            {document.documentElement.dataset.mobile === "true"
              ? "System follows your device."
              : "System follows your desktop. On Omarchy, its current theme is used when available."}
          </p>
          <AppearanceOptions labelledBy={`${ids}-appearance`} />
        </section>
        <LayoutOptions />
        <AccessibilityOptions />
        <AppOptions parts={["application", "updates"]} />
      </>
    );
  else if (shown === "agents")
    panel = (
      <>
        <OrchestratorSettings
          rpc={rpc}
          action={action}
          admin={canAdmin}
          operate={canOperate}
          show={show}
          reload={readShow}
          loaded={settings}
          context={context}
          orchestratorAccess={orchestratorAccess}
          refreshKey={refreshKey}
          infoChanged={infoChanged}
        />
        {!canAdmin ? null : settings ? (
          <ThreadDefaults
            loaded={settings}
            info={info}
            show={show}
            context={context}
          />
        ) : (
          <p className="transcript-loading">
            <Spinner /> Loading settings…
          </p>
        )}
      </>
    );
  else if (shown === "loops")
    panel = <LoopSettingsPanel connected={connected} />;
  else if (shown === "voice")
    panel = (
      <>
        {hostApi.voiceReplies && (
          <section className="settings-section">
            <CloudReplies api={hostApi.voiceReplies} />
          </section>
        )}
        {hostApi.readAloudVoices && (
          <ReadAloudVoiceOptions voices={hostApi.readAloudVoices} />
        )}
        {hostApi.voiceStatus && !hostApi.nativeVoice && (
          <DictationOptions fail={fail} />
        )}
        {hostApi.voiceStatus && <HandsFreeOptions fail={fail} />}
        {hostApi.nativeVoice?.phone && (
          <BackgroundVoiceOptions
            phone={hostApi.nativeVoice.phone}
            fail={fail}
          />
        )}
        {(hostApi.voiceStatus || hostApi.nativeVoice) && (
          <SpokenApprovalsOptions />
        )}
        {canAdmin && (
          <SpeakersPanel
            rpc={rpc}
            action={action}
            cliAction={cliAction}
            fail={fail}
            refreshKey={refreshKey}
          />
        )}
      </>
    );
  else
    panel = (
      <>
        <OfflineOptions />
        <AppOptions parts={["diagnostics"]} />
        {canAdmin && (
          <>
            <HubStoragePanel
              rpc={rpc}
              action={action}
              cliAction={cliAction}
              fail={fail}
              refreshKey={refreshKey}
            />
            {config && (
              <ConfigFileEditor
                config={config}
                text={text}
                setText={setText}
                setConfig={setConfig}
                fail={fail}
              />
            )}
            {loaded && (
              <section className="settings-section">
                <h2>Effective configuration</h2>
                <details>
                  <summary>Show what the running hub uses</summary>
                  <p className="muted">Credentials are left out.</p>
                  <DataView value={loaded} />
                </details>
              </section>
            )}
          </>
        )}
      </>
    );

  return (
    <div className="manager settings-page">
      <header className="section-heading">
        <div>
          <h1>Settings</h1>
          <p>
            {canAdmin
              ? "Make twr feel at home."
              : "Preferences for this device."}
          </p>
        </div>
      </header>
      <div
        className="settings-tabs"
        role="tablist"
        aria-label="Settings sections"
        onKeyDown={(event) => {
          const index = tabs.findIndex((t) => t.id === shown);
          const next = rovingIndex(event.key, index, tabs.length, "horizontal");
          if (next === undefined) return;
          event.preventDefault();
          choose(tabs[next].id);
          tabButtons.current[tabs[next].id]?.focus();
        }}
      >
        {tabs.map((t) => (
          <button
            key={t.id}
            ref={(node) => {
              if (node) tabButtons.current[t.id] = node;
            }}
            type="button"
            role="tab"
            id={`${ids}-tab-${t.id}`}
            aria-selected={shown === t.id}
            aria-controls={`${ids}-panel`}
            tabIndex={shown === t.id ? 0 : -1}
            className={shown === t.id ? "active" : ""}
            onClick={() => choose(t.id)}
          >
            {t.label}
          </button>
        ))}
      </div>
      <div
        id={`${ids}-panel`}
        role="tabpanel"
        aria-labelledby={`${ids}-tab-${shown}`}
        className="settings-panel"
      >
        {panel}
      </div>
    </div>
  );
}

function AccessibilityOptions() {
  const [reader, setReader] = useState(terminalScreenReader);
  return (
    <section className="settings-section">
      <h2>Accessibility</h2>
      <Toggle
        label="Terminal screen reader support"
        detail="Lets VoiceOver, Orca and TalkBack read terminal output. It can slow very busy terminals, so it is off by default."
        checked={reader}
        onChange={(on) => {
          setReader(on);
          setTerminalScreenReader(on);
        }}
      />
    </section>
  );
}

function DictationOptions({ fail }: { fail: (error: unknown) => void }) {
  const [prefs, setPrefs] = useState(dictationPreferences);
  const host = useHostAPI();
  const [local, setLocal] = useState(false);
  useEffect(() => {
    let live = true;
    void host.voiceStatus?.().then(
      (s) => {
        if (live) setLocal(s.local === true);
      },
      () => {
        if (live) setLocal(false);
      },
    );
    return () => {
      live = false;
    };
  }, [host]);
  const [preparing, setPreparing] = useState(false);
  const [installed, setInstalled] = useState(false);
  function save(key: keyof typeof prefs, value: string | boolean) {
    try {
      window.localStorage.setItem(
        "speech." + key,
        typeof value === "string" ? value : value ? "1" : "0",
      );
      setPrefs({ ...prefs, [key]: value });
    } catch (error) {
      fail(error);
    }
  }
  return (
    <section className="settings-section">
      {host.voiceCloud && (
        <CloudDictation api={host.voiceCloud} local={local} />
      )}
      <h2>Local recognition</h2>
      {host.voicePair && (
        <>
          <Toggle
            label="Check manual dictation with Small and Turbo"
            checked={prefs.adaptive}
            detail="Experimental. Detect English and Spanish automatically. A second pass can add delay. If the models disagree about a protected term, repeat the command."
            onChange={(on) => save("adaptive", on)}
          />
          <button
            type="button"
            disabled={preparing || installed}
            onClick={async () => {
              setPreparing(true);
              try {
                await host.voicePair!();
                setInstalled(true);
              } catch (err) {
                fail(err instanceof Error ? err.message : String(err));
              } finally {
                setPreparing(false);
              }
            }}
          >
            {preparing
              ? "Preparing models…"
              : installed
                ? "Models ready"
                : "Install Small and Turbo · up to 1.06 GB"}
          </button>
          <p className="muted">
            Install both before enabling. Your current model still handles
            hands-free speech.
          </p>
        </>
      )}
      {host.voiceCorrections && (
        <SpeechCorrections edit={host.voiceCorrections} />
      )}
      <label>
        Words for push-to-talk
        <input
          maxLength={512}
          spellCheck={false}
          value={prefs.vocabulary}
          placeholder="TWR, Dilo, audio.ts"
          onChange={(event) => save("vocabulary", event.target.value)}
        />
      </label>
      <p className="muted">
        Add up to ten names or filenames, separated by commas. Accents like ñ
        and é are supported. Stored on this computer.
      </p>
      <p className="muted" aria-live="polite">
        {vocabularySummary(prefs.vocabulary)}
      </p>
      <Toggle
        label="Adapt pauses to what I say"
        checked={prefs.quick}
        detail="Experimental. Hands-free can send short questions after 1.5 seconds of quiet and wait at least 3.2 seconds after unfinished phrases like “until”. Off during spoken approvals."
        onChange={(value) => save("quick", value)}
      />
    </section>
  );
}

/** Settings › Voice › Hands-free, on a computer: whether hands-free keeps listening while
 * replies are read (`[voice] listen_while_speaking`). The dock offers it when it can tell
 * headphones are on; here it is for when it cannot. Phones always stop listening while
 * they speak. */
function HandsFreeOptions({ fail }: { fail: (error: unknown) => void }) {
  const host = useHostAPI();
  const [on, setOn] = useState<boolean>();
  useEffect(() => {
    let live = true;
    void host.voiceStatus?.().then(
      (s) => live && setOn(Boolean(s.listenWhileSpeaking)),
      () => live && setOn(false),
    );
    return () => {
      live = false;
    };
  }, [host]);
  return (
    <section className="settings-section">
      <h2>Hands-free</h2>
      <Toggle
        label="Listen while speaking"
        detail="With headphones on, talking interrupts a reply as it is read. Leave it off with speakers: the microphone would hear the reply."
        title="[voice] listen_while_speaking"
        checked={!!on}
        disabled={on === undefined}
        onChange={(value) => {
          setOn(value);
          host
            .configSet(["voice"], "listen_while_speaking", value)
            .catch((error) => {
              setOn(!value);
              fail(error);
            });
        }}
      />
    </section>
  );
}

/** What the background switch says it does (docs/mobile.md, "Voice in the background"). */
export const BACKGROUND_VOICE_DETAIL =
  "Hands-free and reading aloud go on with the screen locked or another app open, and the headset's buttons control them. Off by default: voice stops when twr leaves the screen.";

/** Settings › Voice › In the background, on a phone that can (`capabilities().background`):
 * whether voice goes on off the screen, kept on the phone. Android 13 and later ask for
 * notifications as it is turned on; without them voice goes on unseen in the shade. */
export function BackgroundVoiceOptions({
  phone,
  fail,
}: {
  phone: NativePhone;
  fail: (error: unknown) => void;
}) {
  const [caps, setCaps] = useState<PhoneCapabilities>();
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let live = true;
    phone
      .capabilities()
      .then((c) => live && setCaps(c))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [phone]);
  if (!caps?.background) return null;
  return (
    <section className="settings-section">
      <h2>In the background</h2>
      <Toggle
        label="Keep voice on in the background"
        detail={BACKGROUND_VOICE_DETAIL}
        title="On this phone only"
        checked={caps.backgroundEnabled}
        disabled={busy}
        onChange={(value) => {
          setBusy(true);
          setCaps({ ...caps, backgroundEnabled: value });
          phone
            .setBackground(value)
            .then(setCaps)
            .catch((error) => {
              setCaps({ ...caps, backgroundEnabled: !value });
              fail(error);
            })
            .finally(() => setBusy(false));
        }}
      >
        {caps.backgroundEnabled && caps.notifications === "denied" && (
          <small className="app-option-status" role="status">
            Notifications are off for twr: voice goes on, without its
            notification.
          </small>
        )}
      </Toggle>
    </section>
  );
}

/** Settings › Voice › Spoken approvals: this device's choice (off unless turned on here) to
 * answer a request by voice, with the hub's read-back and a two-word confirmation
 * (docs/voice.md, "Confirming a spoken answer"). The dock's Voice settings has it too. */
function SpokenApprovalsOptions() {
  const [on, setOn] = useState(readSpokenApprovals);
  useEffect(() => onSpokenApprovals(setOn), []);
  // Why they can't be used now (a screen reader, the hub, this device's recognizer).
  const [problem, setProblem] = useState(spokenApprovalsProblem);
  useEffect(() => onSpokenApprovalsProblem(setProblem), []);
  return (
    <section className="settings-section">
      <h2>Spoken approvals</h2>
      <Toggle
        label="Spoken approvals"
        detail={SPOKEN_APPROVALS_DETAIL}
        title="On this device only"
        checked={on}
        onChange={(value) => {
          setOn(value);
          saveSpokenApprovals(value);
        }}
      />
      {on && problem && <p className="muted">{problem}</p>}
    </section>
  );
}

/** Settings › Advanced › Config file: the whole file, behind "Edit config file…" (open
 * while there are unsaved edits). Comments and formatting are kept; a save over a file
 * changed since it was read is refused. */
function ConfigFileEditor({
  config,
  text,
  setText,
  setConfig,
  fail,
}: {
  config: ConfigFile;
  text: string;
  setText: (text: string) => void;
  setConfig: (config: ConfigFile) => void;
  fail: (error: unknown) => void;
}) {
  const hostApi = useHostAPI();
  const editors = useEditorSessions();
  const ids = useId();
  const [open, setOpen] = useState(() => text !== config.content);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  return (
    <section className="settings-section">
      <h2>Config file</h2>
      <p>Every setting, including the ones not shown here.</p>
      <button
        type="button"
        aria-expanded={open}
        aria-controls={`${ids}-editor`}
        onClick={() => setOpen(!open)}
      >
        {open ? "Hide config file" : "Edit config file…"}
      </button>
      <div id={`${ids}-editor`} hidden={!open} className="config-file">
        {open && (
          <>
            <div className="config-path">
              <code>{config.path}</code>
              <button
                className="icon-button"
                aria-label="Show configuration file"
                title="Show configuration file"
                onClick={() => void hostApi.reveal(config.path)}
              >
                <FolderOpen size={16} />
              </button>
            </div>
            <textarea
              className="config-editor"
              aria-label="Configuration TOML"
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                setSaved(false);
                editors.set("config", {
                  text: e.target.value,
                  hash: editors.get("config")?.hash ?? config.hash,
                });
              }}
              spellCheck={false}
              rows={18}
            />
            <div className="manager-actions">
              <button
                className="primary"
                disabled={busy || text === config.content}
                onClick={() => {
                  setBusy(true);
                  void hostApi
                    .configSave(
                      text,
                      editors.get("config")?.hash ?? config.hash,
                    )
                    .then(() => hostApi.configRead())
                    .then((c) => {
                      editors.clear("config");
                      setConfig(c);
                      setText(c.content);
                      setSaved(true);
                    })
                    .catch(fail)
                    .finally(() => setBusy(false));
                }}
              >
                {busy ? <Spinner /> : <Save size={15} />}Save configuration
              </button>
              <button
                onClick={() => {
                  if (
                    text !== config.content &&
                    !window.confirm("Discard your unsaved configuration edits?")
                  )
                    return;
                  void hostApi
                    .configRead()
                    .then((c) => {
                      editors.clear("config");
                      setConfig(c);
                      setText(c.content);
                    })
                    .catch(fail);
                }}
              >
                Reload from disk
              </button>
            </div>
          </>
        )}
      </div>
      <span className="success-text" role="status">
        {saved ? "Saved. Hub settings apply after the hub restarts." : ""}
      </span>
    </section>
  );
}

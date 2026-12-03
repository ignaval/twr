import { lazy, Suspense, type RefObject } from "react";
import { ChevronDown, Square, TerminalSquare, X } from "lucide-react";
import type { Confirmation, HostApi, Setter } from "./appHelpers";
import type { TerminalSnapshots } from "./terminalSnapshots";
import type { TerminalSession } from "./types";
import { Spinner } from "./ui";
const Terminal = lazy(() =>
  import("./Terminal").then((module) => ({ default: module.Terminal })),
);

/** The embedded terminals: their tabs, and the one shown. */
export function TerminalDock({
  terminals,
  terminalVisible,
  setTerminalVisible,
  activeTerminal,
  setActiveTerminal,
  setConfirmation,
  terminalSnapshots,
  hostApi,
  setTerminals,
  fail,
}: {
  terminals: TerminalSession[];
  terminalVisible: boolean;
  setTerminalVisible: Setter<boolean>;
  activeTerminal?: string;
  setActiveTerminal: Setter<string | undefined>;
  setConfirmation: Setter<Confirmation | undefined>;
  terminalSnapshots: RefObject<TerminalSnapshots>;
  hostApi: HostApi;
  setTerminals: Setter<TerminalSession[]>;
  fail: (e: unknown) => void;
}) {
  return (
    <section
      className={`terminal-dock ${terminalVisible ? "" : "collapsed"}`}
      aria-label="Terminals"
    >
      <div className="terminal-tabs">
        <button
          className="icon-button"
          aria-label={
            terminalVisible ? "Collapse terminals" : "Expand terminals"
          }
          title={terminalVisible ? "Collapse terminals" : "Expand terminals"}
          aria-expanded={terminalVisible}
          aria-controls="twr-terminal-content"
          onClick={() => setTerminalVisible((v) => !v)}
        >
          <ChevronDown size={15} />
        </button>
        {terminals.map((t) => (
          <div
            className={`terminal-tab ${t.id === activeTerminal ? "active" : ""}`}
            key={t.id}
          >
            <button
              aria-current={t.id === activeTerminal ? "true" : undefined}
              onClick={() => {
                setActiveTerminal(t.id);
                setTerminalVisible(true);
              }}
            >
              {t.exited ? <Square size={10} /> : <TerminalSquare size={13} />}
              <span>{t.title}</span>
              {t.exited && <span className="visually-hidden"> (exited)</span>}
            </button>
            <button
              aria-label={`Close ${t.title}`}
              title={`Close ${t.title}`}
              onClick={() =>
                setConfirmation({
                  title: "Close terminal?",
                  detail: t.exited
                    ? "Remove this terminal tab?"
                    : "Its interactive program will exit. The hub and other agents keep running.",
                  action: t.exited ? "Remove tab" : "Close terminal",
                  destructive: !t.exited,
                  run: () => {
                    terminalSnapshots.current.changed();
                    void hostApi
                      .terminalClose(t.id)
                      .then(() => {
                        terminalSnapshots.current.removed(t.id);
                        setTerminals((old) => old.filter((s) => s.id !== t.id));
                        if (activeTerminal === t.id)
                          setActiveTerminal(
                            terminals.find((s) => s.id !== t.id)?.id,
                          );
                      })
                      .catch(fail);
                  },
                })
              }
            >
              <X size={12} />
            </button>
          </div>
        ))}
      </div>
      <div
        className="terminal-content"
        id="twr-terminal-content"
        style={{ display: terminalVisible ? "block" : "none" }}
      >
        <Suspense
          fallback={
            <div className="transcript-loading">
              <Spinner />
              Opening terminal…
            </div>
          }
        >
          {terminals.map((t) => (
            <Terminal
              key={t.id}
              session={t}
              visible={terminalVisible && activeTerminal === t.id}
            />
          ))}
        </Suspense>
      </div>
    </section>
  );
}

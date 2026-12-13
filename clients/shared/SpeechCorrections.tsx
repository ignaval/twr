import { useEffect, useState } from "react";

export type SpellingEdit = { action: "add" | "remove"; word: string };
export type SpellingAPI = (edit?: SpellingEdit) => Promise<string[]>;

/** A spelling is a prompt hint, never a substitution rule. */
export function SpeechCorrections({
  edit,
  disabled,
}: {
  edit: SpellingAPI;
  disabled?: boolean;
}) {
  const [words, setWords] = useState<string[]>([]);
  const [value, setValue] = useState("");
  const [pending, setPending] = useState(true);
  const [problem, setProblem] = useState("");
  useEffect(() => {
    let live = true;
    edit()
      .then(
        (result) => {
          if (live) setWords(result);
        },
        () => {
          if (live) setProblem("Could not load spellings.");
        },
      )
      .finally(() => {
        if (live) setPending(false);
      });
    return () => {
      live = false;
    };
  }, [edit]);
  async function update(change: SpellingEdit) {
    if (pending || disabled) return;
    setPending(true);
    setProblem("");
    try {
      setWords(await edit(change));
      if (change.action === "add") setValue("");
    } catch (error) {
      setProblem(
        error instanceof Error ? error.message : "Could not save spelling.",
      );
    } finally {
      setPending(false);
    }
  }
  return (
    <div className="row column">
      <label>
        Shared corrections
        <input
          value={value}
          placeholder="Correct spelling"
          maxLength={64}
          disabled={pending || disabled}
          spellCheck={false}
          onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => {
            if (
              e.key === "Enter" &&
              value.trim() &&
              !e.nativeEvent.isComposing
            ) {
              e.preventDefault();
              void update({ action: "add", word: value });
            }
          }}
        />
      </label>
      <div className="row-detail muted">
        Save up to ten corrected names or filenames for manual dictation in TWR
        and Dilo on this computer. Only the spelling is saved.
      </div>
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <button
          type="button"
          disabled={pending || disabled || !value.trim()}
          onClick={() => void update({ action: "add", word: value })}
        >
          Remember spelling
        </button>
        {words.map((word) => (
          <button
            type="button"
            disabled={pending || disabled}
            key={word}
            aria-label={"Forget " + word}
            onClick={() => void update({ action: "remove", word })}
          >
            {word} ×
          </button>
        ))}
      </div>
      {problem && <span role="alert">{problem}</span>}
    </div>
  );
}

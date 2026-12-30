import { homedir } from "node:os";
import { join } from "node:path";
import { randomUUID } from "node:crypto";
import {
  mkdirSync,
  readFileSync,
  renameSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { manualWords } from "../shared/voiceWords";

// User-wide by design. Never place learned spellings in a repository or hub.
// Only explicit edits are persisted. Recognition cannot write to this file.
export function corrections(change?: unknown, home = homedir()): string[] {
  const dir = join(home, ".config", "twr");
  const file = join(dir, "speech-spellings.json");
  let words: string[] = [];
  try {
    const stored = JSON.parse(readFileSync(file, "utf8"));
    if (!Array.isArray(stored)) throw new Error("Invalid speech spellings");
    words = manualWords(stored, 10).filter(allowed);
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code !== "ENOENT")
      throw new Error("Cannot read shared speech spellings.");
  }
  if (change === undefined) return words;
  if (!change || typeof change !== "object")
    throw new Error("Invalid spelling edit");
  const { action, word } = change as { action: unknown; word: unknown };
  if (
    typeof word !== "string" ||
    word.length > 128 ||
    (action !== "add" && action !== "remove")
  )
    throw new Error("Invalid spelling edit");
  const [clean] = manualWords([word.trim()], 1);
  if (!clean || !allowed(clean))
    throw new Error(
      "Use one name or filename, without paths, control words or secrets.",
    );
  words = words.filter((w) => w.toLowerCase() !== clean.toLowerCase());
  if (action === "add") {
    if (words.length >= 10)
      throw new Error("Remove a spelling first. Up to ten can be shared.");
    words.unshift(clean);
  }
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const tmp = join(dir, ".speech-" + randomUUID());
  try {
    writeFileSync(tmp, JSON.stringify(words) + "\n", {
      flag: "wx",
      mode: 0o600,
    });
    renameSync(tmp, file);
  } finally {
    try {
      unlinkSync(tmp);
    } catch {
      /* already renamed */
    }
  }
  return words;
}

function allowed(word: string) {
  return !/^(?:yes|no|sí|si|allow|confirm|approve|deny|reject|cancel|never|not|nunca|aprobar|aprueba|confirmar|aceptar|autorizar|cancelar|claude|chatgpt|codex|grok|dilo|twr)$/i.test(
    word,
  );
}

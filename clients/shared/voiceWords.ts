/** Keep the renderer, both desktop IPC boundaries and twr-voice's hint_words
 * in sync. Latin letters, digits and filename punctuation, up to 64 UTF-8 bytes. */
export function isVoiceWord(word: string): boolean {
  return (
    /^[A-Za-zÀ-ÖØ-öø-ÿ0-9._][A-Za-zÀ-ÖØ-öø-ÿ0-9._-]{0,63}$/.test(word) &&
    new TextEncoder().encode(word).length <= 64
  );
}

/** Local manual prompts only. Reject the whole input before considering it as
 * a label. Never pull tokens from prose, URLs, paths or the body of a message. */
export function manualWords(input: (string | undefined)[], limit: number) {
  const result: string[] = [];
  const seen = new Set<string>();
  for (const raw of input) {
    if (!raw || typeof raw !== "string") continue;
    const word = raw.normalize("NFC");
    if (
      !isVoiceWord(word) ||
      !/[A-Za-zÀ-ÖØ-öø-ÿ]/.test(word) ||
      /^(?:\.|sk-|gh[pousr]_|github_pat_|AKIA|ASIA|xox[baprs]-|glpat-|AIza|xai-|[a-f0-9]{24,}$)/i.test(
        word,
      )
    )
      continue;
    const lower = word.toLowerCase();
    if (seen.has(lower)) continue;
    seen.add(lower);
    result.push(word);
    if (result.length === limit) break;
  }
  return result;
}

// What a speaker says now, as it reports it (docs/read-aloud.md#highlighting): a small module
// of its own, so the desktop's main process takes it without the renderer's voice code.

/**
 * The message a speaker says now (`reading` of `twr speak --control stdio`'s state lines, or
 * of the gateway's `voice-device-speaker` for a phone): its thread and seq, the utterance
 * being said (from 1) of how many, and that utterance's words (absent from an older `twr`,
 * and while an open message waits for more). docs/read-aloud.md#highlighting.
 */
export interface SpeakerReading {
  thread: string;
  seq: number;
  chunk?: number;
  of?: number;
  text?: string;
}

/** The longest utterance a speaker says (`CHUNK_MAX`), with room to spare. */
const READING_TEXT_MAX = 1000;

/** A speaker's `reading`, its fields checked; undefined when it names no message. */
export function speakerReading(value: unknown): SpeakerReading | undefined {
  const v = value as Record<string, unknown> | null | undefined;
  if (
    !v ||
    typeof v !== "object" ||
    typeof v.thread !== "string" ||
    !v.thread ||
    !Number.isSafeInteger(v.seq)
  )
    return undefined;
  const count = (n: unknown) =>
    Number.isSafeInteger(n) && (n as number) > 0 ? (n as number) : undefined;
  const chunk = count(v.chunk);
  const of = count(v.of);
  const text =
    typeof v.text === "string" &&
    v.text.trim() &&
    v.text.length <= READING_TEXT_MAX
      ? v.text
      : undefined;
  return {
    thread: v.thread,
    seq: v.seq as number,
    ...(chunk !== undefined ? { chunk } : {}),
    ...(of !== undefined ? { of } : {}),
    ...(text !== undefined ? { text } : {}),
  };
}

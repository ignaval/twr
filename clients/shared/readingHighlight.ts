// The sentence being read aloud, highlighted in the conversation (docs/read-aloud.md#highlighting).
// A speaker says a message an utterance at a time (a sentence, or a few short ones, up to 300
// characters) and reports which one (useLocalSpeaker.ts): its message by thread and seq, and its
// words. The words are speech, not the rendered Markdown ("link to github.com" for a link, a
// code block announced, paths shortened), so they are found in the message's rendered text by
// its words in order, tolerating what speech adds or leaves out; what can't be found that way
// is not highlighted at all, never something else.
//
// Nothing here renders React: App puts what is read in a `ReadingStore`, and each message body
// subscribes for itself and marks its own text (the CSS Custom Highlight API, else its blocks),
// so a sentence changing redraws neither the conversation nor the message.
import {
  createContext,
  useContext,
  useLayoutEffect,
  type RefObject,
} from "react";
import { readingBlock, readingBlocks } from "./transcript";
import type { HubEvent } from "./types";
import type { SpeakerReading } from "./speakerReading";

/** The `::highlight()` name of the sentence being read (style.css). */
export const READING_HIGHLIGHT = "twr-reading";
/** Where the Highlight API is missing: the blocks holding the sentence get this attribute. */
export const READING_ATTRIBUTE = "data-reading-sentence";

// ---------------------------------------------------------------------------
// Words

export interface Token {
  word: string;
  /** Where it is in the text it came from: [start, end). */
  start: number;
  end: number;
}

/** Letters and digits, with an apostrophe inside a word kept in it ("don't" is one word). */
const WORD = /[\p{L}\p{N}]+(?:['’][\p{L}\p{N}]+)*/gu;

/** The words of `text`, lower-cased, apostrophes dropped, with where each is. */
export function tokens(text: string): Token[] {
  const out: Token[] = [];
  for (const m of text.matchAll(WORD))
    out.push({
      word: m[0].toLocaleLowerCase().replace(/['’]/g, ""),
      start: m.index!,
      end: m.index! + m[0].length,
    });
  return out;
}

/** How far ahead in the text a word of speech may be, past words speech left out. */
const LOOKAHEAD = 8;
/** How far a word of speech may be found again after something speech replaced (a link's
 * address, a table's layout), when two of its words in a row confirm it. */
const RESYNC = 120;
/** The share of the utterance's words that must be found, in order. */
const ENOUGH = 0.75;

export interface Match {
  /** The first and last word of the text that the utterance covers (token indexes). */
  first: number;
  last: number;
}

/** How near the anchor the next word found must be: one word may come between them (a
 * link's address, a word speech adds). */
const TIGHT = 2;

/** Aligns `needle` with `hay` from `at` (a word equal to `needle[from]`): each word of
 * speech is looked for a little ahead, and further only when the next word confirms it.
 * Undefined when the word after the anchor is not near it: the anchor is a stray word. */
function align(hay: Token[], needle: string[], at: number, from: number) {
  let found = 1;
  let last = at;
  let k = at + 1;
  for (let j = from + 1; j < needle.length; j++) {
    let hit = -1;
    for (let p = k; p < Math.min(hay.length, k + LOOKAHEAD); p++)
      if (hay[p].word === needle[j]) {
        hit = p;
        break;
      }
    if (hit < 0 && j + 1 < needle.length)
      for (let p = k; p < Math.min(hay.length - 1, k + RESYNC); p++)
        if (hay[p].word === needle[j] && hay[p + 1].word === needle[j + 1]) {
          hit = p;
          break;
        }
    if (hit < 0) continue;
    if (found === 1 && hit - at > TIGHT) return undefined;
    found++;
    last = hit;
    k = hit + 1;
  }
  return { found, last };
}

/**
 * Where the utterance `chunk` is in the words `hay`: the first place at or after word `from`
 * where enough of its words are found in order (an utterance is read after the one before it),
 * else the only such place anywhere. Undefined when it isn't there, or is in several places
 * none of which follows `from`: nothing is better than the wrong sentence. `from` null: where
 * the reading is in the text isn't known (it began before the message was on screen), so
 * only a place that is the only one counts. An utterance of one word matches only a text of
 * that one word (a workspace's name said before a message, "a:", must not light up the
 * first "a").
 */
export function matchChunk(
  hay: Token[],
  chunk: string,
  from: number | null = 0,
): Match | undefined {
  const needle = tokens(chunk).map((t) => t.word);
  if (!needle.length || !hay.length) return undefined;
  if (needle.length === 1)
    return hay.length === 1 && hay[0].word === needle[0]
      ? { first: 0, last: 0 }
      : undefined;
  // Speech may say a word or two the text doesn't have first ("link to …"): the first match
  // of any of its first three words anchors it.
  const anchors = Math.min(3, needle.length - 1);
  const candidates: Match[] = [];
  for (let at = 0; at < hay.length; at++) {
    let best: Match | undefined;
    let score = 0;
    for (let a = 0; a < anchors; a++) {
      if (hay[at].word !== needle[a]) continue;
      const aligned = align(hay, needle, at, a);
      if (!aligned) continue;
      const { found, last } = aligned;
      // Words before the anchor are counted as not found.
      if (found > score) {
        score = found;
        best = { first: at, last };
      }
    }
    if (!best) continue;
    // A short utterance must be found whole; a longer one mostly.
    const need =
      needle.length <= 3 ? needle.length : Math.ceil(needle.length * ENOUGH);
    if (score >= need) {
      candidates.push(best);
      // Its words are taken: the next place starts after it.
      at = best.last;
    }
  }
  const next =
    from === null ? undefined : candidates.find((c) => c.first >= from);
  if (next) return next;
  return candidates.length === 1 ? candidates[0] : undefined;
}

// ---------------------------------------------------------------------------
// What is read, and which message it is

/** What this device's speaker says now: `SpeakerReading`, or (an older phone gateway) only
 * the words, which then name no message. */
export type Utterance = Partial<SpeakerReading> & { text?: string };

/** The message being read, in the conversation: its block, and the utterance's words. */
export interface ReadingNow {
  /** The conversation block (its id: the event id of the message). */
  id: string;
  text?: string;
  /** The utterance, from 1, when the speaker says which. */
  chunk?: number;
}

/** A message's Markdown as plain words, near enough for finding an utterance in it. */
function plainWords(markdown: string) {
  return markdown
    .replace(/```[\s\S]*?(```|$)/g, " ")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/<\/?thread[^>]*>/g, " ");
}

/**
 * Which message an utterance belongs to. By its ids when the speaker gives them (the
 * message whose seq it is, or that the seq is part of: transcript.ts `readingBlock`). With
 * words only, among the last few replies on screen: the one they are found in, if only one
 * has them (or `sticky`, the one read so far, does).
 */
export function readingTarget(
  events: HubEvent[],
  utterance: Utterance | undefined,
  sticky?: string,
): ReadingNow | undefined {
  if (!utterance) return undefined;
  const { thread, seq, text, chunk } = utterance;
  if (thread && seq !== undefined) {
    const block = readingBlock(events, thread, seq);
    return block ? { id: block.id, text, chunk } : undefined;
  }
  if (!text || !events.length) return undefined;
  const replies = readingBlocks(events)
    .filter((b) => b.kind === "assistant")
    .slice(-8)
    .filter((b) => !!matchChunk(tokens(plainWords(b.text)), text));
  const block =
    replies.find((b) => b.id === sticky) ||
    (replies.length === 1 ? replies[0] : undefined);
  return block ? { id: block.id, text, chunk } : undefined;
}

/** A value that changes often, told to whoever subscribed (no React state: a component
 * that needs it subscribes itself, so nothing else redraws). Set to an equal value, it
 * tells nobody. */
export class Watched<T> {
  private value?: T;
  private listeners = new Set<() => void>();
  constructor(private same: (a: T, b: T) => boolean) {}
  readonly get = (): T | undefined => this.value;
  set(next: T | undefined) {
    const was = this.value;
    if (
      was === next ||
      (was !== undefined && next !== undefined && this.same(was, next))
    )
      return;
    this.value = next;
    for (const listener of [...this.listeners]) listener();
  }
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };
}

/**
 * How far the reading of a message has got in its text. The store keeps it, not the message's
 * row: a long conversation unmounts a row scrolled away and mounts it again (virtualized), and
 * the row goes on from where the reading is, never back to the first place a sentence said
 * twice is found.
 */
export interface ReadingProgress {
  /** Where each utterance was found (by the speaker's count). */
  found: Map<number, Match>;
  /** Where the last one found ended (a word index): the next is looked for after it. */
  after: number;
  /** Where the utterance being said was found: as the text changes under it (streamed,
   * expanded), it is looked for there again, not after itself. */
  current?: { text: string; chunk?: number; match: Match };
  /** How many utterances of this message were said so far, this one with them: past the
   * first, a row that found none of them doesn't know where the reading is. */
  said: number;
}

/** What the conversation highlights now: App sets it; each message body subscribes. */
export class ReadingStore extends Watched<ReadingNow> {
  private reading?: { id: string; progress: ReadingProgress };
  constructor() {
    super((a, b) => a.id === b.id && a.text === b.text && a.chunk === b.chunk);
  }
  override set(next: ReadingNow | undefined) {
    const was = this.get();
    if (!next) this.reading = undefined;
    else if (next.id !== this.reading?.id)
      this.reading = {
        id: next.id,
        progress: { found: new Map(), after: 0, said: next.text ? 1 : 0 },
      };
    else if (
      next.text &&
      (!was || was.text !== next.text || was.chunk !== next.chunk)
    )
      this.reading.progress.said++;
    super.set(next);
  }
  /** How far the reading of message `id` has got, while it is the one read. */
  progress(id: string): ReadingProgress | undefined {
    return this.reading?.id === id ? this.reading.progress : undefined;
  }
}

/** What this device's speaker says now (useLocalSpeaker.ts). */
export class UtteranceStore extends Watched<Utterance> {
  constructor() {
    super(
      (a, b) =>
        a.thread === b.thread &&
        a.seq === b.seq &&
        a.chunk === b.chunk &&
        a.of === b.of &&
        a.text === b.text,
    );
  }
}

/** The conversation's store of what is read (App's), absent where nothing is read. */
export const ReadingContext = createContext<ReadingStore | undefined>(
  undefined,
);

/** Asked to bring the highlighted sentence into view: the conversation decides whether to
 * (only while it follows its end, or a reading it followed). */
export type Reveal = (rect: () => DOMRect | undefined) => void;
export const ReadingReveal = createContext<Reveal | undefined>(undefined);

// ---------------------------------------------------------------------------
// In the page

/** Elements whose text is never read: code blocks (announced, not read), controls, what
 * is hidden from assistive technology, a worker box's live status. */
const UNREAD = new Set(["PRE", "BUTTON", "SVG", "SCRIPT", "STYLE", "TEXTAREA"]);
/** Elements that end a word: what is in two of them is two words. */
const BLOCKS = new Set([
  "P",
  "LI",
  "DIV",
  "SECTION",
  "ARTICLE",
  "HEADER",
  "FOOTER",
  "BLOCKQUOTE",
  "H1",
  "H2",
  "H3",
  "H4",
  "H5",
  "H6",
  "UL",
  "OL",
  "TABLE",
  "TR",
  "TD",
  "TH",
  "BR",
  "HR",
  "DETAILS",
  "SUMMARY",
]);

interface TextPiece {
  node: Text;
  /** Where its text starts in the joined text. */
  at: number;
}

function unread(element: Element) {
  return (
    UNREAD.has(element.tagName.toUpperCase()) ||
    element.getAttribute("aria-hidden") === "true" ||
    !!element.classList?.contains("worker-box-status")
  );
}

/** The text a message body shows, joined, with where each text node's part is. */
export function textOf(root: Element): { text: string; pieces: TextPiece[] } {
  let text = "";
  const pieces: TextPiece[] = [];
  const walk = (node: Node) => {
    for (const child of Array.from(node.childNodes)) {
      if (child.nodeType === 3) {
        pieces.push({ node: child as Text, at: text.length });
        text += (child as Text).data ?? child.textContent ?? "";
      } else if (child.nodeType === 1) {
        const element = child as Element;
        if (unread(element)) continue;
        const block = BLOCKS.has(element.tagName.toUpperCase());
        if (block) text += "\n";
        walk(element);
        if (block) text += "\n";
      }
    }
  };
  walk(root);
  return { text, pieces };
}

/** The text node and offset of `offset` in the joined text. */
function pointAt(pieces: TextPiece[], offset: number, end: boolean) {
  let lo = 0;
  let hi = pieces.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (pieces[mid].at < offset || (!end && pieces[mid].at === offset))
      lo = mid;
    else hi = mid - 1;
  }
  const piece = pieces[lo];
  return { node: piece.node, offset: offset - piece.at };
}

interface HighlightRegistry {
  get(name: string): unknown;
  set(name: string, value: unknown): void;
  delete(name: string): void;
}
type HighlightConstructor = new (...ranges: Range[]) => unknown;

function highlightApi():
  { registry: HighlightRegistry; Highlight: HighlightConstructor } | undefined {
  const g = globalThis as {
    CSS?: { highlights?: HighlightRegistry };
    Highlight?: HighlightConstructor;
  };
  const registry = g.CSS?.highlights;
  return registry && g.Highlight && typeof document?.createRange === "function"
    ? { registry, Highlight: g.Highlight }
    : undefined;
}

/** A sentence marked in the page, until `clear`. */
export interface Marked {
  match: Match;
  rect(): DOMRect | undefined;
  clear(): void;
}

/** The nearest block element of `node` inside `root` (the fallback's mark goes on it). */
function blockOf(node: Node, root: Element): Element | undefined {
  for (
    let element: Element | null =
      node.nodeType === 1 ? (node as Element) : node.parentElement;
    element && element !== root;
    element = element.parentElement
  )
    if (BLOCKS.has(element.tagName.toUpperCase())) return element;
  return undefined;
}

/**
 * Marks the utterance `text` in `root`'s text, from word `from` on (matchChunk; null: only
 * where it is in one place): a CSS highlight of exactly its words where the browser has the
 * Highlight API (Chromium, Safari 17.2), else an attribute on the blocks that hold them.
 * Undefined when it isn't found.
 */
export function markReading(
  root: Element,
  text: string,
  from: number | null = 0,
): Marked | undefined {
  const { text: shown, pieces } = textOf(root);
  const words = tokens(shown);
  const match = matchChunk(words, text, from);
  if (!match || !pieces.length) return undefined;
  // The sentence's closing marks go with it ("push it?", "done.”").
  const close = words[match.last].end;
  const marks = /^[.!?…:;,"”’)\]]*/.exec(shown.slice(close))![0].length;
  const start = pointAt(pieces, words[match.first].start, false);
  const end = pointAt(pieces, close + marks, true);
  const api = highlightApi();
  if (api) {
    const range = document.createRange();
    range.setStart(start.node, start.offset);
    range.setEnd(end.node, end.offset);
    const highlight = new api.Highlight(range);
    api.registry.set(READING_HIGHLIGHT, highlight);
    return {
      match,
      rect: () => range.getBoundingClientRect?.(),
      clear: () => {
        // Another message may have taken the name since: only this one's goes.
        if (api.registry.get(READING_HIGHLIGHT) === highlight)
          api.registry.delete(READING_HIGHLIGHT);
      },
    };
  }
  // No Highlight API: the blocks from the first word's to the last word's.
  const marked = new Set<Element>();
  const first = pieces.indexOf(
    pieces.find((p) => p.node === start.node) ?? pieces[0],
  );
  const last = pieces.indexOf(
    pieces.find((p) => p.node === end.node) ?? pieces[0],
  );
  for (let i = first; i <= last; i++) {
    const block = blockOf(pieces[i].node, root);
    if (block) marked.add(block);
  }
  if (!marked.size) return undefined;
  for (const element of marked) element.setAttribute(READING_ATTRIBUTE, "");
  const head = [...marked][0];
  return {
    match,
    rect: () => head.getBoundingClientRect?.(),
    clear: () => {
      for (const element of marked) element.removeAttribute(READING_ATTRIBUTE);
    },
  };
}

/**
 * While the message `id` is read aloud, marks the utterance being said in `ref`'s element,
 * as the store says (no render: a subscription of its own). Each utterance is looked for
 * after the one before it (by the speaker's count when it gives one), from where the store
 * says the reading is (a row mounted again goes on from there); the text changing under it (a
 * reply still written, Show full message) has it looked for again where it was, and is
 * watched only while this message is read.
 */
export function useReadingHighlight(
  ref: RefObject<HTMLElement | null>,
  id: string | undefined,
) {
  const store = useContext(ReadingContext);
  const reveal = useContext(ReadingReveal);
  useLayoutEffect(() => {
    const root = ref.current;
    if (!store || !id || !root) return;
    let marked: Marked | undefined;
    let shown: ReadingNow | undefined;
    // The text changed under it (streamed, expanded): found again, where it now is. Watched
    // only while this message is read: every reply on screen has a body.
    const observer =
      typeof MutationObserver === "function"
        ? new MutationObserver(() => {
            if (store.get()?.id === id) apply(true);
          })
        : undefined;
    let watching = false;
    const watch = (on: boolean) => {
      if (!observer || on === watching) return;
      watching = on;
      if (on)
        observer.observe(root, {
          childList: true,
          characterData: true,
          subtree: true,
        });
      else observer.disconnect();
    };
    const apply = (again: boolean) => {
      const now = store.get();
      const mine = now?.id === id ? now : undefined;
      const progress = mine && store.progress(id);
      if (!mine || !progress) {
        marked?.clear();
        marked = undefined;
        shown = undefined;
        watch(false);
        return;
      }
      watch(true);
      if (
        !again &&
        shown &&
        shown.text === mine.text &&
        shown.chunk === mine.chunk
      )
        return;
      // The same utterance as the store last placed: the text changed under it, or this row
      // was mounted again while it is said. Found where it was, and not brought into view
      // again.
      const current =
        progress.current &&
        progress.current.text === mine.text &&
        progress.current.chunk === mine.chunk
          ? progress.current
          : undefined;
      const fresh =
        !current &&
        (!shown || shown.text !== mine.text || shown.chunk !== mine.chunk);
      shown = mine;
      marked?.clear();
      marked = undefined;
      if (!mine.text) return;
      const { found } = progress;
      // Said again (a pause restarts it): where it was. Else after the one before it. Where
      // nothing of this reading was found here and it is past its first utterance (it began
      // before this row was on screen), where it is isn't known: only a sentence found in
      // one place is marked.
      const same = mine.chunk !== undefined ? found.get(mine.chunk) : undefined;
      const before =
        mine.chunk !== undefined ? found.get(mine.chunk - 1) : undefined;
      const known =
        found.size > 0 ||
        progress.after > 0 ||
        (mine.chunk !== undefined ? mine.chunk <= 1 : progress.said <= 1);
      const from = current
        ? current.match.first
        : same
          ? same.first
          : before
            ? before.last + 1
            : mine.chunk === 1
              ? 0
              : known
                ? progress.after
                : null;
      marked = markReading(root, mine.text, from);
      if (!marked) return;
      progress.current = {
        text: mine.text,
        chunk: mine.chunk,
        match: marked.match,
      };
      if (mine.chunk !== undefined) found.set(mine.chunk, marked.match);
      progress.after = marked.match.last + 1;
      if (fresh) reveal?.(marked.rect);
    };
    apply(false);
    const off = store.subscribe(() => apply(false));
    return () => {
      off();
      observer?.disconnect();
      marked?.clear();
    };
  }, [store, reveal, id, ref]);
}

import type { Blockquote, Root, RootContent } from "mdast";
import type { Extension as FromMarkdownExtension } from "mdast-util-from-markdown";
import type { Extension, State, Tokenizer } from "micromark-util-types";
import type { Plugin } from "unified";
import { memo, useContext, type ReactNode } from "react";
import { Markdown } from "./ui";
import {
  WorkerBoxContext,
  WorkerBoxStatus,
  WorkerOpenButton,
  WorkerSteps,
  openFromBox,
} from "./WorkerBox";
import { threadStyle } from "./threadColor";
import type { Thread } from "./types";

declare module "micromark-util-types" {
  interface TokenTypeMap {
    threadDelimiter: "threadDelimiter";
  }
}

declare module "mdast" {
  interface Data {
    threadDelimiter?: Delimiter;
  }
}

type Delimiter = { name?: string; partial?: boolean };
type Options = {
  text: string;
  streaming: boolean;
  threads?: Thread[];
  turnStartedAt?: string;
};
const OPEN = '<thread name="';
const CLOSE = "</thread>";

/** Protocol names are exact identities, never guessed prefixes. Follow the hub's
 * precedence (id, name, alias, former name) and duplicate-name rule: only the
 * sole live match wins. An ambiguous or missing identity keeps a neutral box. */
function sectionThread(threads: Thread[], name: string): Thread | undefined {
  const id = threads.find((thread) => thread.id === name);
  if (id) return id;
  for (const matches of [
    threads.filter((thread) => thread.name === name),
    threads.filter((thread) => thread.aliases?.includes(name)),
  ]) {
    if (!matches.length) continue;
    if (matches.length === 1) return matches[0];
    const live = matches.filter((thread) => !thread.stopped);
    return live.length === 1 ? live[0] : undefined;
  }
  const former = threads.filter((thread) =>
    thread.former_names?.includes(name),
  );
  return former.length === 1 ? former[0] : undefined;
}

function delimiter(line: string, streaming: boolean): Delimiter | undefined {
  const tag = line.trim();
  const name = /^<thread name="([^"\r\n]+)">$/.exec(tag)?.[1].trim();
  if (name) return { name };
  if (tag === CLOSE) return {};
  if (
    streaming &&
    tag &&
    (CLOSE.startsWith(tag) ||
      OPEN.startsWith(tag) ||
      (tag.startsWith(OPEN) && !tag.includes(">")))
  )
    return { partial: true };
}

/** A recognized delimiter can be nested in a list item. Lift it to the document
 * level, splitting each ancestor around it so content stays on the correct side
 * of the section boundary. Only structural containers can be split: definitions
 * and other semantic nodes stay atomic, including their literal thread tags. */
function liftDelimiters(node: RootContent): RootContent[] {
  if (node.data?.threadDelimiter?.partial) return [];
  if (
    node.type !== "list" &&
    node.type !== "listItem" &&
    node.type !== "blockquote"
  )
    return [node];
  const parts: RootContent[] = [];
  let children: RootContent[] = [];
  let changed = false;
  let emitted = false;
  let firstChild = 0;
  const flush = () => {
    if (!children.length) return;
    const fragment = { ...node, children } as typeof node;
    if (node.type === "list" && fragment.type === "list" && node.ordered)
      fragment.start = (node.start ?? 1) + firstChild;
    // A continuation of the same task item must not repeat its checkbox.
    if (fragment.type === "listItem" && emitted) fragment.checked = undefined;
    parts.push(fragment);
    emitted = true;
    children = [];
  };
  for (const [index, child] of node.children.entries()) {
    const lifted = liftDelimiters(child);
    if (lifted.length !== 1 || lifted[0] !== child) changed = true;
    for (const part of lifted) {
      if (part.data?.threadDelimiter) {
        changed = true;
        flush();
        parts.push(part);
      } else {
        if (!children.length) firstChild = index;
        children.push(part);
      }
    }
  }
  if (!changed) return [node];
  flush();
  return parts;
}

/** Register a flow construct, so Markdown decides whether a line is prose or
 * literal code (including fences nested in lists and quotes). A delimiter ends
 * a Markdown block but leaves the whole reply in one document for references. */
const remarkThreadSections: Plugin<[Options], Root> = function ({
  text,
  streaming,
  threads = [],
  turnStartedAt,
}) {
  const tokenize: Tokenizer = function (effects, ok, nok) {
    const offset = this.now().offset;
    const lineStart =
      Math.max(
        text.lastIndexOf("\n", offset - 1),
        text.lastIndexOf("\r", offset - 1),
      ) + 1;
    const newline = text.indexOf("\n", offset);
    const carriage = text.indexOf("\r", offset);
    const lineEnd = Math.min(
      newline === -1 ? text.length : newline,
      carriage === -1 ? text.length : carriage,
    );
    // A quote/list marker before '<' makes this an example, not a protocol tag.
    if (
      !/^[ \t]*$/.test(text.slice(lineStart, offset)) ||
      !delimiter(
        text.slice(offset, lineEnd),
        streaming && lineEnd === text.length,
      )
    )
      return nok;

    const consume: State = (code) => {
      // Micromark represents CRLF, LF and CR with these virtual character codes.
      if (code === null || code === -3 || code === -4 || code === -5) {
        effects.exit("threadDelimiter");
        return ok(code);
      }
      effects.consume(code);
      return consume;
    };
    return (code) => {
      effects.enter("threadDelimiter");
      return consume(code);
    };
  };
  const fromMarkdown: FromMarkdownExtension = {
    enter: {
      threadDelimiter(token) {
        const value = this.sliceSerialize(token);
        this.enter(
          {
            type: "html",
            value,
            data: { threadDelimiter: delimiter(value, streaming) },
          },
          token,
        );
      },
    },
    exit: {
      threadDelimiter(token) {
        this.exit(token);
      },
    },
  };
  const data = this.data() as {
    micromarkExtensions?: Extension[];
    fromMarkdownExtensions?: FromMarkdownExtension[];
  };
  (data.micromarkExtensions ??= []).push({
    flow: { 60: { name: "threadDelimiter", tokenize } },
  });
  (data.fromMarkdownExtensions ??= []).push(fromMarkdown);

  return (tree) => {
    const sections: RootContent[] = [];
    let name: string | undefined;
    let body: RootContent[] = [];
    const flush = () => {
      if (name !== undefined || body.length) {
        const thread =
          name === undefined ? undefined : sectionThread(threads, name);
        // Names and aliases can be reused after deletion. The current match must
        // demonstrably predate its turn, whose start survives filtered history. Missing
        // dates and equal millisecond timestamps stay neutral (Date.parse loses
        // finer precision). Do not fall through to a weaker identity match.
        const predatesTurn =
          Date.parse(thread?.created_at ?? "") <
          Date.parse(turnStartedAt ?? "");
        // mdast properties become HTML attributes; threadStyle validates the
        // accent and supplies the same theme inks used by the thread cards.
        const style = Object.entries(
          threadStyle(predatesTurn ? thread?.accent : undefined),
        )
          .map(([key, value]) => `${key}:${value}`)
          .join(";");
        const content: Blockquote = {
          type: "blockquote",
          children: body as Blockquote["children"],
          data: { hName: "div", hProperties: { className: ["markdown"] } },
        };
        sections.push(
          name === undefined
            ? content
            : {
                type: "blockquote",
                data: {
                  hName: "section",
                  hProperties: {
                    className: ["thread-message"],
                    ariaLabel: name,
                    ...(style ? { style } : {}),
                    // The thread it is (the same match its colour needs): its box opens
                    // the worker's drawer (WorkerBox.tsx › ThreadSection).
                    ...(predatesTurn && thread
                      ? { dataThread: thread.id }
                      : {}),
                  },
                },
                children: [
                  {
                    type: "paragraph",
                    children: [{ type: "text", value: name }],
                    data: {
                      hName: "div",
                      hProperties: {
                        className: ["thread-message-name", "thread-ink"],
                      },
                    },
                  },
                  content,
                ],
              },
        );
      }
      body = [];
    };
    for (const node of tree.children.flatMap(liftDelimiters)) {
      const tag = node.data?.threadDelimiter;
      if (tag) {
        if (tag.partial) continue;
        flush();
        name = tag.name;
      } else {
        body.push(node);
      }
    }
    flush();
    // The last section of each thread in the reply: the one that may end with what the
    // worker does now (WorkerBox.tsx › ThreadSection).
    const seen = new Set<string>();
    for (const section of [...sections].reverse()) {
      const properties = section.data?.hProperties as
        Record<string, unknown> | undefined;
      const id = properties?.dataThread;
      if (typeof id !== "string" || seen.has(id)) continue;
      seen.add(id);
      properties!.dataLast = "true";
    }
    tree.children = sections;
  };
};

/**
 * The threads an orchestrator reply's `<thread>` sections name, as its boxes match them
 * (`remarkThreadSections`: the thread must predate the reply's turn), in order. Lines in a
 * fenced code block are code, not sections.
 */
export function sectionThreadIds(
  text: string,
  threads: Thread[],
  turnStartedAt?: string,
): string[] {
  if (!text.includes(OPEN)) return [];
  const ids: string[] = [];
  let fence: string | undefined;
  for (const line of text.split("\n")) {
    const marker = /^\s{0,3}(`{3,}|~{3,})/.exec(line)?.[1];
    if (marker) {
      if (!fence) fence = marker[0];
      else if (marker[0] === fence) fence = undefined;
      continue;
    }
    if (fence) continue;
    const name = delimiter(line, false)?.name;
    if (name === undefined) continue;
    const thread = sectionThread(threads, name);
    if (
      thread &&
      Date.parse(thread.created_at ?? "") < Date.parse(turnStartedAt ?? "")
    )
      ids.push(thread.id);
  }
  return ids;
}

export const ThreadMessage = memo(function ThreadMessage({
  text,
  streaming,
  threads,
  turnStartedAt,
}: Options) {
  if (!text.includes("<")) return <Markdown text={text} />;
  return (
    <Markdown
      text={text}
      className="thread-sections"
      remarkPlugins={[
        [remarkThreadSections, { text, streaming, threads, turnStartedAt }],
      ]}
    />
  );
});

/** The worker a hub update is about. The hub names it by id (`about_thread`), never by
 * name: a name can be reused once its thread is deleted, an id cannot. An id that matches no
 * listed thread, or the orchestrator, gets no box. */
export function aboutThread(
  threads: Thread[] | undefined,
  id: string | undefined,
): Thread | undefined {
  if (!id) return undefined;
  return threads?.find((thread) => thread.id === id && !thread.is_orchestrator);
}

/** A hub update about `thread` (a report, a request, a run of routine updates), drawn in
 * the same box as an orchestrator reply's `<thread>` section: framed in the thread's colour
 * and titled with its name. In a conversation with workers (WorkerBox.tsx), ⤢ or a click
 * opens the worker's drawer, and the box drawn `live` (the worker's latest) ends with what
 * it does now. Without a thread, the content as it is. */
export function ThreadBox({
  thread,
  children,
  live = false,
}: {
  thread?: Thread;
  children: ReactNode;
  /** The worker's latest box in the conversation: its status line shows. */
  live?: boolean;
}) {
  const boxes = useContext(WorkerBoxContext);
  if (!thread) return <>{children}</>;
  return (
    <section
      className="thread-message"
      aria-label={thread.name}
      style={threadStyle(thread.accent)}
      onClick={boxes ? openFromBox(boxes.open, thread.id) : undefined}
      data-opens={boxes ? "drawer" : undefined}
    >
      {boxes && <WorkerOpenButton thread={thread} open={boxes.open} />}
      <div className="thread-message-name thread-ink">{thread.name}</div>
      {children}
      <WorkerSteps thread={thread} />
      {live && <WorkerBoxStatus thread={thread} />}
    </section>
  );
}

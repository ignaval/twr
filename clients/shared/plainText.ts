/** Markdown as one line of plain words, for the places that show a report's text in a line
 * or two (a thread's card, a fold's summary): its marks go, its words stay. */
export function plainText(markdown: string): string {
  return (
    markdown
      // An escaped mark is text: set aside while the marks go, then put back as itself.
      .replace(/\\([\\`*_{}[\]()#+\-.!>~|])/g, (_all, mark: string) =>
        String.fromCharCode(0xe000 + mark.charCodeAt(0)),
      )
      .replace(/```[^\n]*\n?([\s\S]*?)(```|$)/g, " $1 ")
      .replace(/!?\[([^\]]*)\]\([^)\s]*(?:\s+"[^"]*")?\)/g, "$1")
      .replace(/^\s{0,3}(?:#{1,6}\s+|>\s?|[-*+]\s+(?:\[[ xX]\]\s+)?)/gm, "")
      .replace(/^\s*(?:[-*_]\s*){3,}$/gm, "")
      .replace(/`+([^`]*)`+/g, "$1")
      .replace(/(\*\*|__|~~)(?=\S)([\s\S]*?\S)\1/g, "$2")
      .replace(/(^|[^\w*])\*(?=[^\s*])([^*\n]*[^\s*])\*(?!\w)/g, "$1$2")
      .replace(/(^|\W)_(?=[^\s_])([^_\n]*[^\s_])_(?!\w)/g, "$1$2")
      .replace(/[\ue000-\ue07f]/g, (kept) =>
        String.fromCharCode(kept.charCodeAt(0) - 0xe000),
      )
      .replace(/\s+/g, " ")
      .trim()
  );
}

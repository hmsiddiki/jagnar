/**
 * Step 56: the chat's last answer as plain words to read aloud (the speaker beside − / +). Markdown marks are left
 * out, code blocks are said as "code block skipped", links by their words.
 */
import type { Item } from "./events";

/** The agent's last answer: its words after the last message sent to it (not the text still being written). */
export function lastAnswer(items: readonly Item[]): string {
  let from = 0;
  for (let i = items.length - 1; i >= 0; i--) {
    if (items[i].kind === "user") {
      from = i + 1;
      break;
    }
  }
  return items
    .slice(from)
    .filter((i): i is Extract<Item, { kind: "text" }> => i.kind === "text" && !i.live)
    .map((i) => i.text)
    .join("\n\n");
}

/** Markdown as words a speech voice can read. */
export function speakable(md: string): string {
  return (
    md
      .replace(/\r\n?/g, "\n")
      // Fenced code (closed, or left open at the end).
      .replace(/^ {0,3}(```|~~~)[^\n]*\n[\s\S]*?(?:^ {0,3}\1[^\n]*$|(?![\s\S]))/gm, "\nCode block skipped.\n")
      // Pictures, then links: their words.
      .replace(/!\[([^\]]*)\]\([^)]*\)/g, (_, alt: string) => (alt ? `Picture: ${alt}.` : "A picture."))
      .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
      .replace(/<?https?:\/\/[^\s>)]+>?/g, "a link")
      // Inline code: its words.
      .replace(/`([^`\n]+)`/g, "$1")
      // Headings, quotes, list marks, task boxes, rules.
      .replace(/^ {0,3}#{1,6}[ \t]+/gm, "")
      .replace(/^ {0,3}>[ \t]?/gm, "")
      .replace(/^[ \t]*(?:[-*+]|\d+[.)])[ \t]+(?:\[[ xX]\][ \t]+)?/gm, "")
      .replace(/^ {0,3}(?:[-*_][ \t]*){3,}$/gm, "")
      // Table rows: cells as a list; separator rows gone.
      .replace(/^[ \t]*\|?(?:[ \t]*:?-{2,}:?[ \t]*\|)+[ \t]*:?-*:?[ \t]*\|?[ \t]*$/gm, "")
      .replace(/^[ \t]*\|(.*)\|[ \t]*$/gm, (_, row: string) =>
        row
          .split("|")
          .map((c) => c.trim())
          .join(", "),
      )
      // Emphasis and strike marks.
      .replace(/(\*\*|__)(.+?)\1/g, "$2")
      .replace(/(^|[^\w*])[*_]([^*_\n]+)[*_](?=[^\w*]|$)/g, "$1$2")
      .replace(/~~(.+?)~~/g, "$1")
      // Blank-line runs to one pause.
      .replace(/\n{3,}/g, "\n\n")
      .trim()
  );
}

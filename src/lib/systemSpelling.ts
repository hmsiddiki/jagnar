/** Spelling fixes on the Mac and Linux (owner, 2026-12-03: "all browsers have a spell checker"). Their web views do not
 * hand their menu to the app as WebView2 does on Windows, so Jagnar asks the system's spell checker itself (NSSpellChecker
 * on the Mac, the Hunspell dictionaries on Linux) for the word under the right-click and puts the fixes on top of its
 * own menu. Picking one replaces the word as typing would (undo works). */
import { invoke } from "@tauri-apps/api/core";
import { contextMenu, type MenuGroups } from "$lib/stores/contextMenu.svelte";

export interface Word {
  word: string;
  start: number;
  end: number;
}

/** Letters, digits and the apostrophes inside a word ("don't", "l'été"), in any script. */
const WORD = /[\p{L}\p{M}\p{N}'’]/u;

/** The word around position `at` of `text` (at its start, inside or right after it), or null. Apostrophes at its ends
 * are left out; a word of digits only is no word to check. */
export function wordAt(text: string, at: number): Word | null {
  at = Math.max(0, Math.min(at, text.length));
  let start = at;
  let end = at;
  while (start > 0 && WORD.test(text[start - 1])) start--;
  while (end < text.length && WORD.test(text[end])) end++;
  while (start < end && /['’]/.test(text[start])) start++;
  while (end > start && /['’]/.test(text[end - 1])) end--;
  const word = text.slice(start, end);
  if (!word || !/\p{L}/u.test(word)) return null;
  return { word, start, end };
}

type Field = HTMLInputElement | HTMLTextAreaElement;

const COPIED = [
  "fontFamily",
  "fontSize",
  "fontWeight",
  "fontStyle",
  "letterSpacing",
  "wordSpacing",
  "lineHeight",
  "textTransform",
  "textIndent",
  "tabSize",
  "paddingTop",
  "paddingRight",
  "paddingBottom",
  "paddingLeft",
  "borderTopWidth",
  "borderRightWidth",
  "borderBottomWidth",
  "borderLeftWidth",
  "borderStyle",
  "boxSizing",
] as const;

/** The position in the field's text under the point (x, y): a field's text is not in the page, so an unseen copy of it
 * with the same font and size is laid over the field for one moment and asked. Null when the point is not on text. */
export function offsetAt(field: Field, x: number, y: number): number | null {
  const doc = field.ownerDocument;
  const at = (doc as Document & { caretRangeFromPoint?: (x: number, y: number) => Range | null }).caretRangeFromPoint;
  if (!at) return null;
  const cs = getComputedStyle(field);
  const r = field.getBoundingClientRect();
  const twin = doc.createElement("div");
  for (const p of COPIED) twin.style[p] = cs[p];
  Object.assign(twin.style, {
    position: "fixed",
    left: `${r.left}px`,
    top: `${r.top}px`,
    width: `${r.width}px`,
    height: `${r.height}px`,
    overflow: "hidden",
    whiteSpace: field.tagName === "TEXTAREA" ? "pre-wrap" : "pre",
    overflowWrap: "break-word",
    opacity: "0",
    zIndex: "2147483647",
    margin: "0",
  });
  twin.textContent = field.value;
  doc.body.appendChild(twin);
  twin.scrollTop = field.scrollTop;
  twin.scrollLeft = field.scrollLeft;
  try {
    const range = at.call(doc, x, y);
    return range && twin.contains(range.startContainer) ? range.startOffset : null;
  } finally {
    twin.remove();
  }
}

/** Puts `fix` in place of the word, as typing would: undo takes it back. */
export function replaceWord(field: Field, w: Word, fix: string): void {
  if (field.value.slice(w.start, w.end) !== w.word) return;
  field.focus();
  field.setSelectionRange(w.start, w.end);
  if (!document.execCommand("insertText", false, fix)) {
    field.setRangeText(fix, w.start, w.end, "end");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  }
}

interface Checked {
  wrong: boolean;
  fixes: string[];
}

/** The menu's spelling part for a checked word: the fixes (at most six), then "Add to dictionary". */
export function spellingPart(w: Word, checked: Checked, put: (fix: string) => void, learn: () => void): MenuGroups {
  if (!checked.wrong) return [];
  const fixes = checked.fixes.slice(0, 6);
  return [
    fixes.length
      ? fixes.map((f) => ({ label: f, action: () => put(f) }))
      : [{ label: "No spelling fixes", action: () => {}, disabled: true }],
    [{ label: "Add to dictionary", action: learn }],
  ];
}

/** Right-click in a field that checks spelling (Mac, Linux): the field's own menu, with the system's fixes for the word
 * under the pointer on top when it is misspelled. */
export function showWithSpelling(e: MouseEvent, field: Field, groups: MenuGroups): void {
  e.preventDefault();
  e.stopPropagation();
  const x = e.clientX;
  const y = e.clientY;
  const picked = field.selectionStart !== field.selectionEnd;
  const at = picked ? (field.selectionStart ?? 0) : (offsetAt(field, x, y) ?? field.selectionStart ?? 0);
  const w = wordAt(field.value, at);
  if (!w || (picked && field.value.slice(field.selectionStart ?? 0, field.selectionEnd ?? 0).trim() !== w.word)) {
    contextMenu.showAt(x, y, groups, false);
    return;
  }
  invoke<Checked>("spelling_suggest", { word: w.word })
    .then((checked) =>
      contextMenu.showAt(
        x,
        y,
        [
          ...spellingPart(
            w,
            checked,
            (fix) => replaceWord(field, w, fix),
            () => void invoke("spelling_learn", { word: w.word }).catch(() => {}),
          ),
          ...groups,
        ],
        false,
      ),
    )
    .catch(() => contextMenu.showAt(x, y, groups, false));
}

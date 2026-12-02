/** The browser's menu for a right-click in a text field, as the app hands it over ("jagnar-spelling"): the spelling
 * fixes and "Add to dictionary" go to the top of Jagnar's own menu; the browser's other items are left out (Jagnar's
 * menu has its own Cut, Copy, Paste and Select all). */
export interface BrowserItem {
  name: string;
  label: string;
  commandId: number;
  kind: string;
  enabled: boolean;
}

/** The browser's everyday items: never shown as fixes. */
const EVERYDAY = new Set([
  "cut",
  "copy",
  "paste",
  "pasteAndMatchStyle",
  "pasteasplaintext",
  "selectAll",
  "undo",
  "redo",
  "emoji",
  "inspectElement",
  "print",
  "saveAs",
  "share",
  "writingDirection",
  "spellCheckLanguages",
  "other",
]);

export function spellingGroups(items: BrowserItem[]): { fixes: BrowserItem[]; add: BrowserItem | null } {
  const add = items.find((i) => i.kind === "command" && /dictionary/i.test(i.name + " " + i.label)) ?? null;
  const fixes: BrowserItem[] = [];
  for (const i of items) {
    if (i.kind === "separator") break;
    if (i.kind !== "command" || !i.enabled || i === add || EVERYDAY.has(i.name) || !i.label.trim()) continue;
    fixes.push(i);
  }
  return { fixes, add };
}

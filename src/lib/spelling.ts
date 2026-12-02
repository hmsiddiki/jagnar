/** What `nativeSpellingMenu` reads of a text field. */
export interface FieldLike {
  tagName: string;
  type?: string;
  spellcheck: boolean;
  readOnly?: boolean;
  disabled?: boolean;
}

/** Right-click in a text field: where the browser checks spelling, its own menu shows (with the suggested fixes for a
 * misspelled word, which a page cannot read); Jagnar's menu stays for fields without spelling (paths, codes, keys). */
export function nativeSpellingMenu(field: FieldLike | null | undefined): boolean {
  if (!field || !field.spellcheck || field.readOnly || field.disabled) return false;
  if (field.tagName.toUpperCase() === "TEXTAREA") return true;
  return ["", "text", "search"].includes(field.type ?? "");
}

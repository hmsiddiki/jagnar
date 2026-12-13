/**
 * Step 78: the window's state as plain text, for a look at Jagnar's own window. The accessibility tree of a webview
 * misses most of its inner parts, so the window tells what it shows itself: the open view and project (facts from the
 * stores), the open dialogs, and each visible card or panel with its buttons and a few recent timeline lines. It is
 * read from the page in a generic way (roles, headings, buttons) so it stays right as components change.
 */

/** A visible piece of the page, cut down to what the text needs. */
export interface Snap {
  tag: string;
  role: string;
  /** aria-label. */
  label: string;
  /** The class names, for telling cards and timelines apart. */
  cls: string;
  /** The words of a button, heading or timeline line. */
  text: string;
  disabled: boolean;
  /** "selected", "pressed", "current", "open" or "closed" when the page says so. */
  state: string;
  children: Snap[];
}

/** What the stores know: shown as the first lines. */
export interface Facts {
  project?: string;
  machine?: string;
  view?: string;
  settings?: string | null;
}

const MAX_GROUPS = 14;
const MAX_BUTTONS = 12;
const MAX_LINES = 4;
const MAX_TEXT = 70;
const MAX_ALL = 2500;

const HEADING = /^h[1-6]$/;
const GROUP_TAG = /^(section|article|aside|nav|main|dialog|form)$/;
const GROUP_ROLE = /^(dialog|alertdialog|region|tabpanel|group|complementary|navigation|main)$/;
const GROUP_CLASS = /(^|[\s_-])(card|run-screen|wait|question|sheet|popup|dialog|panel|bubble|banner)([\s_-]|$)/;

function clip(text: string, max = MAX_TEXT): string {
  const one = text.replace(/\s+/g, " ").trim();
  return one.length > max ? `${one.slice(0, max)}…` : one;
}

function isDialog(n: Snap): boolean {
  return n.role === "dialog" || n.role === "alertdialog" || n.tag === "dialog";
}

function isButton(n: Snap): boolean {
  return n.tag === "button" || n.role === "button" || n.role === "tab" || n.role === "menuitem";
}

function isGroup(n: Snap): boolean {
  return isDialog(n) || GROUP_TAG.test(n.tag) || GROUP_ROLE.test(n.role) || GROUP_CLASS.test(n.cls);
}

function isTimeline(n: Snap): boolean {
  return /timeline/.test(n.cls) && (n.tag === "ol" || n.tag === "ul");
}

/** A group's name: its aria-label, else its first heading (or bold word), else its first class. */
function nameOf(n: Snap): string {
  if (n.label) return clip(n.label);
  const find = (x: Snap): string => {
    for (const c of x.children) {
      if ((HEADING.test(c.tag) || c.tag === "strong") && c.text) return c.text;
      if (isGroup(c) || isButton(c)) continue;
      const deeper = find(c);
      if (deeper) return deeper;
    }
    return "";
  };
  return clip(find(n)) || n.cls.split(/\s+/)[0] || n.tag;
}

function buttonText(n: Snap): string {
  const words = clip(n.text) || clip(n.label) || "(no name)";
  const marks = [n.state, n.disabled ? "disabled" : ""].filter(Boolean);
  return marks.length ? `${words} [${marks.join(", ")}]` : words;
}

interface Group {
  name: string;
  dialog: boolean;
  buttons: string[];
  lines: string[];
}

/** Walks the page: each group takes the buttons and timeline lines that belong to it and not to a group inside it. */
function collect(n: Snap, into: Group[], current: Group): void {
  for (const c of n.children) {
    if (isGroup(c)) {
      const g: Group = { name: nameOf(c), dialog: isDialog(c), buttons: [], lines: [] };
      into.push(g);
      collect(c, into, g);
      continue;
    }
    if (isButton(c)) {
      current.buttons.push(buttonText(c));
      continue;
    }
    if (isTimeline(c)) {
      const lines = c.children.map((l) => clip(l.text, 120)).filter(Boolean);
      current.lines.push(...lines.slice(-MAX_LINES));
      continue;
    }
    collect(c, into, current);
  }
}

function list(items: string[], max: number): string {
  const shown = items.slice(0, max).join(", ");
  return items.length > max ? `${shown}, and ${items.length - max} more` : shown;
}

/** The window's state in a few lines. */
export function stateText(root: Snap, facts: Facts): string {
  const out: string[] = [];
  const where = [
    facts.project ? `project "${facts.project}"` : "no project open",
    facts.machine ? `on ${facts.machine}` : "",
    facts.settings ? `settings page open (${facts.settings})` : facts.view ? `view: ${facts.view}` : "",
  ].filter(Boolean);
  out.push(`Jagnar window: ${where.join(", ")}.`);

  const top: Group = { name: "", dialog: false, buttons: [], lines: [] };
  const groups: Group[] = [];
  collect(root, groups, top);
  const useful = (g: Group) => g.buttons.length > 0 || g.lines.length > 0;
  const dialogs = groups.filter((g) => g.dialog && useful(g));
  const cards = groups.filter((g) => !g.dialog && useful(g));
  if (dialogs.length === 0) out.push("No dialog is open.");
  for (const g of dialogs) {
    out.push(`Dialog "${g.name}": buttons ${list(g.buttons, MAX_BUTTONS) || "none"}.`);
    if (g.lines.length) out.push(...g.lines.map((l) => `  ${l}`));
  }
  for (const g of cards.slice(0, MAX_GROUPS)) {
    out.push(`${g.name}: buttons ${list(g.buttons, MAX_BUTTONS) || "none"}.`);
    if (g.lines.length) out.push(`  Last lines: ${g.lines.join(" | ")}`);
  }
  if (cards.length > MAX_GROUPS) out.push(`(${cards.length - MAX_GROUPS} more cards not listed.)`);
  if (top.buttons.length) out.push(`Elsewhere in the window: buttons ${list(top.buttons, MAX_BUTTONS + 3)}.`);
  const all = out.join("\n");
  return all.length > MAX_ALL ? `${all.slice(0, MAX_ALL)}…` : all;
}

/** The minimal part of a page element that `snapshot` reads (a DOM Element has it). */
export interface PageElement {
  tagName: string;
  className?: unknown;
  textContent: string | null;
  children: ArrayLike<PageElement>;
  getAttribute(name: string): string | null;
  hasAttribute?(name: string): boolean;
}

/** Whether an element is shown now: not hidden, not display:none, and laid out. Injected so tests need no layout. */
export type Shown = (el: PageElement) => boolean;

/** A real element's visibility, by its attributes and its computed style. */
export const shownInPage: Shown = (el) => {
  const e = el as unknown as Element;
  if (e.getAttribute("hidden") !== null || e.getAttribute("aria-hidden") === "true") return false;
  const css = getComputedStyle(e);
  if (css.display === "none" || css.visibility === "hidden") return false;
  return e.getClientRects().length > 0;
};

function stateOf(el: PageElement): string {
  const a = (k: string) => el.getAttribute(k);
  if (a("aria-selected") === "true") return "selected";
  if (a("aria-pressed") === "true") return "pressed";
  if (a("aria-current") && a("aria-current") !== "false") return "current";
  if (a("aria-expanded") === "true") return "open";
  if (a("aria-expanded") === "false") return "closed";
  return "";
}

const SKIP = /^(script|style|svg|canvas|noscript|template|textarea|input|select)$/;
/** Fields that hold a secret or a typed value: their text never goes into the state, wherever they sit. */
const SECRET = /(pass(word|phrase)?|token|secret|api[-_ ]?key|credential|otp|pin\b|cvv)/i;

/** Whether an element's own value or text is something typed or secret: it is never read. */
function typed(el: PageElement): boolean {
  const tag = el.tagName.toLowerCase();
  if (SKIP.test(tag)) return true;
  const a = (k: string) => el.getAttribute(k) ?? "";
  const editable = a("contenteditable");
  if (editable !== "" && editable !== "false") return true;
  if (a("role") === "textbox" || a("role") === "combobox" || a("role") === "searchbox") return true;
  if (a("type").toLowerCase() === "password" || a("data-secret") !== "") return true;
  const cls = typeof el.className === "string" ? el.className : "";
  return SECRET.test(`${a("name")} ${a("id")} ${cls}`) && !(tag === "button" || a("role") === "button");
}

/** The words of an element without the text of typed fields or secrets inside it (names of buttons are fine). */
function wordsOf(el: PageElement): string {
  let text = el.textContent ?? "";
  const hide = (n: PageElement) => {
    for (let i = 0; i < n.children.length; i++) {
      const c = n.children[i];
      if (typed(c)) {
        const v = c.textContent ?? "";
        if (v) text = text.split(v).join(" ");
      } else hide(c);
    }
  };
  hide(el);
  return text;
}

/** Cuts a page element down to what the text needs, leaving out everything that is not shown. */
export function snapshot(el: PageElement, shown: Shown = shownInPage): Snap | null {
  const tag = el.tagName.toLowerCase();
  if (typed(el) || !shown(el)) return null;
  const role = el.getAttribute("role") ?? "";
  const cls = typeof el.className === "string" ? el.className : "";
  const wordy =
    tag === "button" ||
    role === "button" ||
    role === "tab" ||
    role === "menuitem" ||
    HEADING.test(tag) ||
    tag === "strong";
  const children: Snap[] = [];
  for (let i = 0; i < el.children.length; i++) {
    const c = snapshot(el.children[i], shown);
    if (c) children.push(c);
  }
  const line = tag === "li";
  return {
    tag,
    role,
    label: el.getAttribute("aria-label") ?? "",
    cls,
    text: wordy || line ? clip(wordsOf(el), 160) : "",
    disabled: el.getAttribute("disabled") !== null || el.getAttribute("aria-disabled") === "true",
    state: stateOf(el),
    children,
  };
}

/** The state of the page under `root`, with the store facts. */
export function windowState(root: PageElement, facts: Facts, shown: Shown = shownInPage): string {
  const snap = snapshot(root, shown);
  if (!snap) return "Jagnar window: nothing is shown.";
  return stateText(snap, facts);
}

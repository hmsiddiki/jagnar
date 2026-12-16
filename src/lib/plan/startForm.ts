/**
 * Runner v2's start form (docs/RUNNER-V2.md section 9, "Granted (asked once, in the start form)"): what the check
 * before the run proposes (grants, logins, secrets, checks), answered by the owner in one form and signed once. The
 * core keeps the form (`plan/v2/startform.rs`); this file only shapes the owner's answers. A secret's value travels
 * once to the core, which puts it in the credential store; nothing here keeps it.
 */

export type StartKind = "grant" | "login" | "secret" | "choice" | "check" | "never";

/** One item of the form, as the core sends it. */
export interface StartItem {
  id: number;
  kind: StartKind;
  /** The step it was proposed for ("" for the whole plan). */
  step: string;
  /** Every step that needs it. */
  steps: string[];
  /** What it is, in plain words. */
  words: string;
  why: string;
  /** "allowed" (the step's Allowed line) or "planner". */
  source: string;
  body: Record<string, unknown>;
  /** The secret names a value is asked for (a login: its user and password). */
  secrets: string[];
  /** The owner's answer once signed ("" before). */
  answer: string;
}

/** A step as the form shows it: the parts the planner proposed. */
export interface StartStep {
  number: string;
  title: string;
  goal: string;
  requirements: string[];
  design: string;
  checks: string[];
  allowed: string[];
  /** Whether the step has a check the runner runs itself. */
  runnable: boolean;
}

export interface StartForm {
  planId: number;
  status: "proposed" | "signed";
  signedAt: number | null;
  items: StartItem[];
  steps: StartStep[];
  /** The chat about the form since it was proposed (step 66), oldest first. */
  chat: ChatLine[];
  /** Changes the plan agent proposed in the chat that wait for the owner's yes there, in plain words. */
  held: string[];
  /** Ids of the unanswered items whose steps all lie outside the steps the run is limited to ("For later steps"). */
  later?: number[];
  /** F58: after signing, a run that waited for the form was started again (false: it could not, `text` says why). */
  goesOn?: boolean | string;
  text?: string;
}

/** The steps a run is limited to, as the core reads them: a range text ("1-2, 5") or one step ("only this one"). */
export interface StartScope {
  ranges: string;
  /** The one step of an "Only this one step" run ("" when none was found: nothing is chosen); null: not that mode. */
  onlyStep: string | null;
}

/** The scope the window's start settings give the form: the same steps the core will run (see `plan/v2/start.rs`). */
export function startScope(
  ranges: string,
  onlyOne: boolean,
  fromLine: number,
  open: { line: number; number?: string | null }[],
  coveredFirst: string | null | undefined,
): StartScope {
  if (onlyOne) return { ranges: "", onlyStep: coveredFirst ?? "" };
  const text = ranges.trim();
  if (text) return { ranges: text, onlyStep: null };
  // No range: the run starts at the start line's step.
  if (fromLine > 0) {
    const first = open.filter((s) => s.line >= fromLine).find((s) => s.number)?.number;
    const n = first ? parseInt(first, 10) : NaN;
    if (Number.isFinite(n) && n > 1) return { ranges: `${n}-${Number.MAX_SAFE_INTEGER}`, onlyStep: null };
  }
  return { ranges: "", onlyStep: null };
}

/** A choice the model sorted as an easy-to-change detail: left to the steps with a default, never blocking. */
export function isLeftToSteps(item: StartItem): boolean {
  return (
    item.kind === "choice" &&
    item.body?.left_to_steps === true &&
    typeof item.body?.default === "string" &&
    item.body.default.trim() !== ""
  );
}

/** The default a left-to-the-steps item hands to the steps. */
export function defaultOf(item: StartItem): string {
  return typeof item.body?.default === "string" ? item.body.default : "";
}

/** The items the owner answers now: not a "never" one, not answered before, not left for later steps or the steps. */
export function asked(form: StartForm): StartItem[] {
  return form.items.filter((i) => askable(i) && !i.answer && !isLeftToSteps(i) && !form.later?.includes(i.id));
}

/** The unanswered items left to the steps (shown folded under "Left to the steps"; an answer is optional). */
export function leftItems(form: StartForm): StartItem[] {
  return form.items.filter((i) => isLeftToSteps(i) && !i.answer && !form.later?.includes(i.id));
}

/** The items left for later steps (folded under "For later steps"; they need no answer now). */
export function laterItems(form: StartForm): StartItem[] {
  return form.items.filter((i) => form.later?.includes(i.id));
}

/** One line of the start form's chat. */
export interface ChatLine {
  who: "owner" | "agent";
  words: string;
}

/** One answer for the core: yes / no for a grant or check, given / skip for a login or secret. */
export interface StartAnswer {
  id: number;
  answer: Choice;
  values: Record<string, string>;
  /** An owner-step choice's meaning for the run, when it is known: from the option picked, or from the reader. */
  mode?: OwnerMode;
}

/** What the run does with a step only the owner can do: the owner's choice in the form, enforced by the core. */
export type OwnerMode = "leave_open" | "skip" | "do_it";

const OWNER_MODES: OwnerMode[] = ["leave_open", "skip", "do_it"];

/** Whether the item is a choice about a step only the owner can do (its options carry what each means). */
export function isOwnerStep(item: StartItem): boolean {
  return item.kind === "choice" && item.body?.owner_step === true;
}

/** The mode of an offered option the owner's answer is, or null (then his own words need the reader). */
export function modeOfOption(item: StartItem, said: string): OwnerMode | null {
  const options = Array.isArray(item.body?.options) ? (item.body.options as string[]) : [];
  const modes = Array.isArray(item.body?.modes) ? (item.body.modes as string[]) : [];
  const at = options.findIndex((o) => o.trim().toLowerCase() === said.trim().toLowerCase());
  const m = at >= 0 ? modes[at] : undefined;
  return OWNER_MODES.find((x) => x === m) ?? null;
}

/** The owner-step answers whose words are none of the offered options: the reader maps each to a mode (or asks again). */
export function needsReading(form: StartForm, draft: Draft): { item: StartItem; said: string }[] {
  return asked(form)
    .filter((i) => isOwnerStep(i) && draft.choices[i.id] === "given")
    .map((item) => ({ item, said: draft.values[item.id]?.answer?.trim() ?? "" }))
    .filter((x) => x.said && !modeOfOption(x.item, x.said));
}

export type Choice = "yes" | "no" | "given" | "skip" | "found";

/** The owner's answers while the form is open: a choice per item and the values typed for a given secret. */
export interface Draft {
  choices: Record<number, Choice | undefined>;
  values: Record<number, Record<string, string> | undefined>;
}

export const emptyDraft = (): Draft => ({ choices: {}, values: {} });

/** The form's parts, in the order they are shown. */
export const SECTIONS: { kind: StartKind; title: string; hint: string }[] = [
  {
    kind: "grant",
    title: "What the run may do",
    hint: "Each one covers its whole kind for the whole plan, so the run never asks about it again.",
  },
  { kind: "login", title: "Logins", hint: "Kept in this computer's credential store only; every step gets them." },
  { kind: "secret", title: "Secrets", hint: "Kept in this computer's credential store only; every step gets them." },
  {
    kind: "choice",
    title: "Your choices",
    hint: "Plain questions only you can settle. Your answer goes to every step as your final word; it is not a secret.",
  },
  { kind: "check", title: "Checks", hint: "A step had no check the runner can run; this is the one proposed." },
  { kind: "never", title: "Never during a run", hint: "No answer can open these; the step leaves them to you." },
];

/** Whether the owner answers the item (a "never" item is only shown). */
/** The names a "given" answer needs a typed value for: a choice has one text, "answer"; a secret, its names. */
export function valueNames(item: StartItem): string[] {
  return item.kind === "choice" ? ["answer"] : item.secrets;
}

/** The answers a choice offers as quick picks (its options), or none. */
export function optionsOf(item: StartItem): string[] {
  const o = item.body?.options;
  return Array.isArray(o) ? o.filter((x): x is string => typeof x === "string" && x !== "") : [];
}

export function askable(item: StartItem): boolean {
  return item.kind !== "never";
}

/** The answers an item offers, with their words. */
/** The answers an item offers; a login or secret the project already holds (`foundIn`, step 65) offers that one first. */
export function choicesFor(kind: StartKind, foundIn = ""): [Choice, string][] {
  switch (kind) {
    case "grant":
      return [
        ["yes", "Allow"],
        ["no", "No"],
      ];
    case "check":
      return [
        ["yes", "Use this check"],
        ["no", "No"],
      ];
    case "choice":
      return [
        ["given", "Answer it"],
        ["skip", "Leave it to the steps"],
      ];
    case "login":
    case "secret":
      return [
        ...(foundIn ? ([["found", `Use the one found in ${foundIn}`]] as [Choice, string][]) : []),
        ["given", "Enter it now"],
        ["skip", "Do without it"],
      ];
    default:
      return [];
  }
}

/** The form's non-empty parts, each with its items. */
export function sections(form: StartForm): { kind: StartKind; title: string; hint: string; items: StartItem[] }[] {
  // A form signed before shows only what is still unanswered; the "never" lines only the first time.
  const shown = form.items.filter(
    (i) => !form.later?.includes(i.id) && !isLeftToSteps(i) && (i.kind === "never" ? form.signedAt == null : !i.answer),
  );
  return SECTIONS.map((s) => ({ ...s, items: shown.filter((i) => i.kind === s.kind) })).filter(
    (s) => s.items.length > 0,
  );
}

/** What is still left before the form can be signed, in plain words (empty: it can be signed). */
export function missing(form: StartForm, draft: Draft): string[] {
  const out: string[] = [];
  // A left-to-the-steps item needs nothing, but an answer the owner started must be finished.
  for (const item of [...asked(form), ...leftItems(form).filter((i) => draft.choices[i.id] === "given")]) {
    const choice = draft.choices[item.id];
    const offered = choicesFor(item.kind, foundIn(item)).map(([c]) => c);
    if (!choice || !offered.includes(choice)) {
      out.push(`"${item.words}": choose an answer`);
      continue;
    }
    if (choice === "given") {
      const empty = valueNames(item).filter((n) => !draft.values[item.id]?.[n]?.trim());
      if (empty.length) out.push(`"${item.words}": enter ${empty.join(" and ")}`);
    }
  }
  return out;
}

/** The answers the core signs with: a value only for a given secret, and only the names it asks for. */
export function toAnswers(form: StartForm, draft: Draft): StartAnswer[] {
  return [...asked(form), ...leftItems(form)].flatMap((item) => {
    const answer = draft.choices[item.id];
    if (!answer) return [];
    // A left item the owner did not answer himself stays with the steps' default.
    if (isLeftToSteps(item) && answer !== "given") return [];
    const values: Record<string, string> = {};
    if (answer === "given")
      for (const n of valueNames(item)) {
        const v = draft.values[item.id]?.[n];
        if (v) values[n] = v;
      }
    return [{ id: item.id, answer, values }];
  });
}

/** What the owner has picked or typed and not signed yet, for the form's chat: a choice's typed words, but a login's or
 * secret's value never (only that it was given). */
export function toChatDraft(form: StartForm, draft: Draft): StartAnswer[] {
  return toAnswers(form, draft).map((a) => {
    const kind = form.items.find((i) => i.id === a.id)?.kind;
    return kind === "choice" ? a : { ...a, values: {} };
  });
}

/** "Allow all": every grant and check not answered yet gets yes (logins and secrets stay the owner's). */
export function allowAll(form: StartForm, draft: Draft): Draft {
  const choices = { ...draft.choices };
  for (const item of asked(form))
    if ((item.kind === "grant" || item.kind === "check") && !choices[item.id]) choices[item.id] = "yes";
  return { ...draft, choices };
}

/** A draft with a typed value set (a new object, so the form sees the change). */
export function withValue(draft: Draft, id: number, name: string, value: string): Draft {
  return { ...draft, values: { ...draft.values, [id]: { ...draft.values[id], [name]: value } } };
}

/** A draft with a choice made; leaving "given" forgets the values typed for it. */
export function withChoice(draft: Draft, id: number, choice: Choice): Draft {
  const values = { ...draft.values };
  if (choice !== "given") delete values[id];
  return { choices: { ...draft.choices, [id]: choice }, values };
}

/** Steps the form shows as having no check the runner runs (they go to the owner's review list). */
export function stepsWithoutCheck(form: StartForm): StartStep[] {
  const proposed = new Set(form.items.filter((i) => i.kind === "check").flatMap((i) => i.steps));
  return form.steps.filter((s) => !s.runnable && !proposed.has(s.number));
}

/** What a signed form says, in plain words. */
export function signedLine(form: StartForm): string {
  if (form.status !== "signed") return "";
  const by = (a: string) => form.items.filter((i) => i.answer === a);
  const left = by("left");
  const parts: string[] = [];
  const allowed = by("yes").filter((i) => i.kind === "grant");
  const checks = by("yes").filter((i) => i.kind === "check");
  if (allowed.length) parts.push(`allowed: ${allowed.map((i) => i.words).join("; ")}`);
  if (by("no").length)
    parts.push(
      `not allowed: ${by("no")
        .map((i) => i.words)
        .join("; ")}`,
    );
  const keys = by("given").filter((i) => i.kind !== "choice");
  if (keys.length) parts.push(`given: ${keys.flatMap((i) => i.secrets).join(", ")}`);
  const answers = by("given").filter((i) => i.kind === "choice");
  if (answers.length)
    parts.push(`answered: ${answers.map((i) => `${i.words} ${String(i.body?.answered ?? "")}`.trim()).join("; ")}`);
  if (by("skip").length)
    parts.push(
      `done without: ${by("skip")
        .map((i) => i.words)
        .join("; ")}`,
    );
  if (left.length)
    parts.push(`left to the steps: ${left.map((i) => `${i.words} (${defaultOf(i) || "their pick"})`).join("; ")}`);
  if (checks.length) parts.push(`checks added: ${checks.map((i) => i.words).join("; ")}`);
  const head = "Start form signed; nothing in it is asked again";
  return parts.length ? `${head}. ${parts.join(" · ")}` : `${head}.`;
}

/** The project file an item's value was found in (step 65), or "". */
export function foundIn(item: StartItem): string {
  const f = item.body?.found_in;
  return typeof f === "string" ? f : "";
}

// --- the chat on the form (step 66) ---------------------------------------------------------------------------------

/** The answer the chat picked for the owner, or "" (the owner still signs). */
export function picked(item: StartItem): Choice | "" {
  const p = item.body?.picked;
  return typeof p === "string" && choicesFor(item.kind, foundIn(item)).some(([c]) => c === p) ? (p as Choice) : "";
}

/** Whether two items are the same proposal (an id the core frees can come back for a new item). */
const same = (a: StartItem | undefined, b: StartItem) => !!a && a.kind === b.kind && a.body?.key === b.body?.key;

/**
 * The owner's draft after the form changed from the chat: answers for items that are gone (or whose id now holds
 * another item) are forgotten; an answer the chat picked shows as chosen when it is new or nothing was chosen yet.
 */
export function afterChange(before: StartForm | null, after: StartForm, draft: Draft): Draft {
  const choices: Draft["choices"] = {};
  const values: Draft["values"] = {};
  for (const it of after.items) {
    const old = before?.items.find((i) => i.id === it.id);
    const kept = same(old, it);
    let choice = kept ? draft.choices[it.id] : undefined;
    const p = picked(it);
    if (p && (!choice || !kept || (old && picked(old) !== p))) choice = p;
    if (choice) choices[it.id] = choice;
    if (kept && choice === "given" && draft.values[it.id]) values[it.id] = draft.values[it.id];
  }
  return { choices, values };
}

/** Who said a chat line, in the card's words. */
export function chatWho(line: ChatLine): string {
  return line.who === "owner" ? "You" : "Plan agent";
}

/** What the card says about changes that wait for the owner's yes in the chat ("" when none). */
export function heldLine(form: StartForm): string {
  return form.held?.length ? `Waiting for your yes in the chat: ${form.held.join("; ")}.` : "";
}

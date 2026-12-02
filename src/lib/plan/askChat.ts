// The talk that settles a run's questions (owner 2026-12-02): the questions stay as a list, and a chat beside them
// lets the owner answer in his own words, by text or voice, one or all at once ("forget about that rule, go on").
// A session weighs each answer, asks back when it is not clear, and writes a short verdict under the question it
// settles. Used before a run (the check, left list + chat) and in the Inbox during a run (one question + a short
// chat); the verdicts go to the run as the owner's answers. Each turn is one call with the whole talk so far, so any
// agent can do it.

export interface AskQuestion {
  /** "q1", "q2", ... (stable for the talk). */
  id: string;
  /** The question itself, short. */
  text: string;
  /** Why it is asked (said in the chat when the owner asks why). */
  why?: string;
  /** What Jagnar would do without an answer. */
  suggestion?: string;
  /** The settled answer, written under the question. */
  verdict?: string;
  /** Settled before the talk (from memory, or a sensible default Jagnar takes); still changeable in the chat. */
  settledBefore?: boolean;
}

export interface ChatLine {
  who: "owner" | "jagnar";
  text: string;
}

export interface ChatReply {
  /** What Jagnar says back (short, plain). */
  say: string;
  verdicts: { id: string; verdict: string }[];
  /** Questions the owner's answers open up. */
  add: { text: string; suggestion: string }[];
  /** Verdicts taken back (the owner changed his mind and the new answer is not clear yet). */
  reopen: string[];
}

export const CHAT_RULES = [
  "You are the check before a plan run that goes on alone, with nobody watching. Your goal: talk out now everything",
  "the run will need, so the run never has to ask the owner in the middle.",
  "Understand the owner's words by their meaning, in any language, typed or spoken (spoken words can be misheard: read",
  'them generously). He may answer one question, several, or all at once, or say something like "forget about that',
  'rule, go on": that is a clear answer too; follow it.',
  'When an answer settles a question, give its verdict: one short line saying what the run will do ("Test on a',
  'scratch copy, then apply to the project"). Never a verdict he did not give or clearly agree to, except: when he',
  "says to use your suggestions, the suggestions are the verdicts.",
  "When an answer is not clear enough to act on, ask back in one short question (say), and give no verdict for it.",
  "When he asks why, or asks something, answer in a few plain sentences.",
  "Add a new question only when his answer opens a choice that only he can make. Never ask what the run can find or",
  "settle itself: addresses, logins, folders, settings and versions in the project's files, how to test (checks it",
  "runs itself), a throwaway test account on a local site. The run settles those; at most say so in one line.",
  "Logins and passwords are typed in the login boxes of the check (kept private), never in this chat; if he asks how",
  "to give one, say that in one line.",
  '"say" is short and plain: at most three sentences, no code names without saying what they are, no markdown. After',
  "verdicts, name the next open question briefly so the talk goes on; when none is open, say the run is ready to start.",
];

/** During a run (the Inbox): the run stopped at this question and goes on with the verdict. */
const DURING_RULES = [
  "You are helping a plan run that goes on alone, with nobody watching. It stopped at the question below and goes on",
  "with the verdict you settle with the owner now.",
];

/** The prompt for one turn of the talk. `during`: the Inbox, while the run goes on. */
export function chatPrompt(
  context: string,
  questions: AskQuestion[],
  talk: ChatLine[],
  said: string,
  during = false,
): string {
  const rules = during
    ? [
        ...DURING_RULES,
        ...CHAT_RULES.slice(2).map((l) =>
          l.replace(
            "when none is open, say the run is ready to start.",
            "when none is open, say the run goes on with it.",
          ),
        ),
      ]
    : CHAT_RULES;
  const list = questions
    .map((q) => {
      const state = q.verdict ? `SETTLED${q.settledBefore ? " (before the talk)" : ""}: ${q.verdict}` : "OPEN";
      const extra = [q.why ? `why: ${q.why}` : "", q.suggestion ? `your suggestion: ${q.suggestion}` : ""]
        .filter(Boolean)
        .join("; ");
      return `- ${q.id} [${state}] ${q.text}${extra ? ` (${extra})` : ""}`;
    })
    .join("\n");
  const before = talk
    .slice(-16)
    .map((l) => `${l.who === "owner" ? "Owner" : "You"}: ${l.text}`)
    .join("\n");
  return [
    ...rules,
    "",
    "About the run:",
    context.trim() || "(nothing more)",
    "",
    "The questions (id [state] question):",
    list || "(none)",
    "",
    before ? `The talk so far:\n${before}\n` : "",
    `The owner says now: ${said.trim()}`,
    "",
    "Answer with JSON only:",
    '{"say":"...","verdicts":[{"id":"q1","verdict":"..."}],"add":[{"text":"a new short question","suggestion":"what you would do"}],"reopen":[]}',
  ]
    .filter((l, i, a) => !(l === "" && a[i - 1] === ""))
    .join("\n");
}

/** Reads one turn's answer; text that is not the JSON is said as it is (nothing settled). */
export function parseChatReply(raw: string, questions: AskQuestion[]): ChatReply {
  const ids = new Set(questions.map((q) => q.id));
  const empty: ChatReply = { say: "", verdicts: [], add: [], reopen: [] };
  const start = raw.indexOf("{");
  const end = raw.lastIndexOf("}");
  if (start < 0 || end <= start) return { ...empty, say: raw.trim() };
  let v: Record<string, unknown>;
  try {
    v = JSON.parse(raw.slice(start, end + 1));
  } catch {
    return { ...empty, say: raw.trim() };
  }
  const str = (x: unknown) => (typeof x === "string" ? x.trim() : "");
  const arr = (x: unknown) =>
    Array.isArray(x) ? (x as Record<string, unknown>[]).filter((y) => y && typeof y === "object") : [];
  return {
    say: str(v.say),
    verdicts: arr(v.verdicts)
      .map((x) => ({ id: str(x.id), verdict: str(x.verdict) }))
      .filter((x) => ids.has(x.id) && x.verdict),
    add: arr(v.add)
      .map((x) => ({ text: str(x.text), suggestion: str(x.suggestion) }))
      .filter((x) => x.text)
      .slice(0, 4),
    reopen: Array.isArray(v.reopen) ? (v.reopen as unknown[]).map(str).filter((id) => ids.has(id)) : [],
  };
}

/** The questions after one turn: verdicts written, reopened ones open again, new ones added at the end. */
export function applyReply(questions: AskQuestion[], r: ChatReply): AskQuestion[] {
  const out = questions.map((q) => {
    const v = r.verdicts.find((x) => x.id === q.id);
    if (v) return { ...q, verdict: v.verdict, settledBefore: false };
    if (r.reopen.includes(q.id)) return { ...q, verdict: undefined, settledBefore: false };
    return q;
  });
  let n = questions.reduce((m, q) => Math.max(m, Number(q.id.slice(1)) || 0), 0);
  for (const a of r.add) {
    if (out.some((q) => q.text.toLowerCase() === a.text.toLowerCase())) continue;
    n += 1;
    out.push({ id: `q${n}`, text: a.text, suggestion: a.suggestion || undefined });
  }
  return out;
}

/** What Jagnar says first: how many things it needs, and the first one (said out loud too when voice is on). */
export function opening(questions: AskQuestion[], during = false): string {
  const open = questions.filter((q) => !q.verdict);
  // A run's question: the question itself first (owner 2026-12-03: the talk, and so the voice reading it, had only
  // "Answer here"), then how to answer.
  if (during)
    return open.length
      ? `${open[0].text}${open[0].suggestion ? ` I suggest: ${open[0].suggestion}` : ""} Answer here in your own words, by text or voice. I will ask back if anything is unclear, then the run goes on with it.`
      : "Answered. The run goes on with it.";
  if (!open.length) return "I have everything I need. Start the run when you are ready, or tell me anything to change.";
  const first = open[0];
  const more = open.length === 1 ? "I need one thing from you." : `I need ${open.length} things from you.`;
  return `${more} First: ${first.text}${first.suggestion ? ` I suggest: ${first.suggestion}` : ""} Answer here in your own words, by text or voice.`;
}

/** The next open question, said after a turn that left it open (for reading aloud). */
export function nextOpen(questions: AskQuestion[]): AskQuestion | null {
  return questions.find((q) => !q.verdict) ?? null;
}

/** The check's findings as the talk's questions: q1.. are the check's questions (in order), then what must be set up
 * before the run. One Jagnar settles itself (a sensible default, or the project memory) starts settled and folded. */
export function questionsFromCheck(c: {
  questions: { question: string; because: string; recommended: string; sort: string; fromMemory: boolean }[];
  setup: { what: string; why: string }[];
}): AskQuestion[] {
  const asked = c.questions.map((q, i) => {
    const mine = q.fromMemory || q.sort !== "you";
    return {
      id: `q${i + 1}`,
      text: q.question,
      why: q.because || undefined,
      suggestion: q.recommended || undefined,
      verdict: mine && q.recommended ? q.recommended : undefined,
      settledBefore: mine && !!q.recommended,
    };
  });
  const setup = c.setup.map((x, i) => ({
    id: `q${c.questions.length + i + 1}`,
    text: x.what,
    why: x.why || undefined,
  }));
  return [...asked, ...setup];
}

/** The talk's verdicts beyond the check's own questions, as notes every step of the run gets. */
export function agreedNotes(questions: AskQuestion[], checkQuestions: number): string[] {
  return questions
    .slice(checkQuestions)
    .filter((q) => q.verdict)
    .map((q) => `Agreed with the owner before the run: ${q.text} -> ${q.verdict}`);
}

/** A held step's question that asks for a login, password, key or token: answered in the run panel's private box,
 * never in a talk (its words would go to a model). */
export function asksForLogin(text: string): boolean {
  return /\b(password|passphrase|passcode|api[ -]?key|secret key|access token|credentials?|log ?in details|sign[- ]in details|username and password|admin login)\b/i.test(
    text,
  );
}

// S5, deciding simple things on this computer (owner 2026-12-01/02): what was said is matched by meaning (the voice
// helper's small sentence model, any language) against short ways of saying each thing Jagnar can do at once. Sure =
// done at once with no model call; not sure = the model, as before. Not a word list: the model compares meanings,
// these sentences only say what each action is. Measured 2026-12-02 on English and Bangla: at 0.88 / 0.03, 17 of 23
// commands decided here, none wrong; all other talk went to the model.
import type { VoiceReply } from "$lib/stores/voice.svelte";

export interface MeaningChoice {
  id: string;
  says: string[];
}

/** Other talk: questions, work for the agent, things on the computer. It never wins; it keeps near misses out. */
const OTHER_TALK = [
  "what is the weather today",
  "how do I fix this error",
  "tell the agent to stop editing that file",
  "write a function that sorts a list",
  "what did the agent change",
  "open youtube",
  "open my downloads folder",
  "close spotify",
  "find my invoice pdf",
  "search the web for the news",
  "explain this code",
  "what is two plus two",
  "who are you",
  "what is running right now",
  "stop the music",
  "go to google.com",
  "send a message in the chat saying hello",
  "can you read this file",
  "set a timer for ten minutes",
  "remind me later",
  "what's the date today",
  "how much did the run cost",
  "is the plan done",
  "tell me a joke",
  "open the file index.php",
];

/** Things with consequences need a clearer match (a run stopped, another machine shown, how it listens). */
const CAREFUL = /^app:(run|machine|listening|hearing):/;

/** One action line of the app's list ("settings:voice: open Settings at Voice (...)") as ways of saying it. */
export function saysOfAction(line: string): MeaningChoice | null {
  const at = line.indexOf(": ");
  if (at < 1) return null;
  const id = line.slice(0, at);
  const desc = line
    .slice(at + 2)
    .replace(/\s*\([^)]*\)/g, "")
    .replace(/\s+/g, " ")
    .trim();
  if (!desc) return null;
  const says = [desc];
  const settings = /^open Settings at (.+)$/.exec(desc);
  if (settings) says.push(`open ${settings[1]} settings`);
  const project = /^open the project "(.+)"$/.exec(desc);
  if (project) says.push(`switch to the project ${project[1]}`, `open ${project[1]}`);
  const machine = /^show the machine "(.+)"$/.exec(desc);
  if (machine) says.push(`switch to ${machine[1]}`);
  if (id === "machine:this") says.push("switch to this computer");
  // PLAN-ASSISTANT 7: its own face
  if (id === "assistant:show") says.push("show your face", "let me see you");
  if (id === "assistant:hide") says.push("hide your face", "go out of sight for now");
  if (id === "assistant:float") says.push("float on top of my screen", "come out of the window");
  if (id === "assistant:back") says.push("go back into the window", "stop floating");
  if (id === "assistant:fullscreen") says.push("go full screen", "fill the screen");
  if (id === "assistant:window") says.push("leave full screen", "exit full screen");
  if (id === "assistant:compact") says.push("make yourself small", "compact");
  if (id === "assistant:big") says.push("make yourself big", "show yourself bigger");
  return { id: `app:${id}`, says };
}

/** Everything that can be decided here now. `unsaid`: it was cut off, so "go on" means something. */
export function meaningChoices(actionLines: string, unsaid: boolean): MeaningChoice[] {
  const out: MeaningChoice[] = [
    {
      id: "end",
      says: [
        "stop listening",
        "that's all, thanks",
        "goodbye",
        "bye Jagnar",
        "I'm done, thank you",
        "nothing else, thanks",
      ],
    },
    // Its name alone is a call or a cut-in while it talks: it listens, never ends the talk (owner 2026-12-21: a bare
    // "Jagnar." came closest to "bye Jagnar" and ended the talk).
    { id: "call", says: ["Jagnar", "hey Jagnar", "Jagnar, listen", "are you there, Jagnar", "wait, Jagnar"] },
    {
      id: "read",
      says: ["read the chat", "read me the last reply", "read what the agent said", "read that reply to me"],
    },
    {
      id: "read_on",
      says: ["read every chat reply out loud from now on", "keep reading the answers aloud from now on"],
    },
    { id: "read_off", says: ["stop reading the replies aloud", "don't read the chat answers out loud"] },
    { id: "time", says: ["what time is it", "tell me the time"] },
  ];
  if (unsaid)
    out.push({ id: "go_on", says: ["go on", "continue", "carry on with what you were saying", "keep going"] });
  for (const line of actionLines.split("\n")) {
    const c = saysOfAction(line.trim());
    if (c) out.push(c);
  }
  out.push({ id: "none", says: OTHER_TALK });
  return out;
}

/** The helper's pick, checked once more: things with consequences need a clearer win. */
export function sureEnough(pick: string, score: number, next: number): boolean {
  if (!pick || pick === "none") return false;
  if (CAREFUL.test(pick)) return score >= 0.92 && score - next >= 0.05;
  return true;
}

const OK: Record<string, string> = {
  en: "OK.",
  hi: "ठीक है।",
  ar: "حسناً.",
  de: "Okay.",
  es: "Vale.",
  fr: "D'accord.",
  id: "Oke.",
  it: "Va bene.",
  ja: "了解です。",
  ko: "알겠습니다.",
  nl: "Oké.",
  pl: "Dobrze.",
  pt: "Certo.",
  ru: "Хорошо.",
  tr: "Tamam.",
  uk: "Добре.",
  vi: "Được.",
};

const YES: Record<string, string> = {
  en: "Yes?",
  hi: "जी?",
  ar: "نعم؟",
  de: "Ja?",
  es: "¿Sí?",
  fr: "Oui ?",
  id: "Ya?",
  it: "Sì?",
  ja: "はい？",
  ko: "네?",
  nl: "Ja?",
  pl: "Tak?",
  pt: "Sim?",
  ru: "Да?",
  tr: "Efendim?",
  uk: "Так?",
  vi: "Vâng?",
};

/** The reply the window carries out for a sure pick (the same handling as the model's replies). */
export function replyForPick(pick: string, lang: string, now: Date): VoiceReply | null {
  const ok = OK[lang] ?? OK.en;
  if (pick === "end") return { do: "end", say: ok };
  if (pick === "call") return { do: "answer", say: YES[lang] ?? YES.en };
  if (pick === "go_on") return { do: "go_on" };
  if (pick === "read") return { do: "read", back: 1 };
  if (pick === "read_on") return { do: "read_on" };
  if (pick === "read_off") return { do: "read_off" };
  if (pick === "time") {
    let say: string;
    try {
      say = now.toLocaleTimeString(lang || "en", { hour: "numeric", minute: "2-digit" });
    } catch {
      say = now.toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
    }
    return { do: "answer", say };
  }
  if (pick.startsWith("app:")) return { do: "app", action: pick.slice(4), say: ok };
  return null;
}

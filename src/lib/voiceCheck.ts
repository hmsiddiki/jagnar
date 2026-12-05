/**
 * The voice check's steps and results in words (docs/PLAN-VOICE-CHECK.md V6). The helper measures (check.rs); this
 * turns its numbers into sentences and the chosen advice into what is changed.
 */

export const CHECK_STEPS = [
  { id: "quiet", title: "Your room", ask: "Stay quiet for 5 seconds, so I can hear your room." },
  {
    id: "voice",
    title: "Your voice",
    ask: 'In your normal voice, from where you usually sit, say: "Hey Jagnar, what\'s the weather like today?"',
  },
  {
    id: "echo",
    title: "My voice from your speakers",
    ask: "I'll say a sentence. Please stay quiet while I talk.",
  },
  {
    id: "talk_over",
    title: "Talking over me",
    ask: 'I\'ll talk again. While I am talking, say: "Wait, what time is it?"',
  },
] as const;

export type CheckStep = (typeof CHECK_STEPS)[number]["id"];

/** What the helper measured (check.rs Numbers; each step fills its own). */
export type CheckNumbers = {
  room_db?: number;
  room_peak_db?: number;
  gated?: number;
  voice_peak_db?: number;
  voice_db?: number;
  clipped?: number;
  wake?: boolean;
  heard_match?: number;
  echo_db?: number;
  echo_left_db?: number;
  echo_fired?: boolean;
  over_heard?: boolean;
  over_match?: number;
};

/** One thing to change or to tell (check.rs Advice). `system`: the computer's own setting, changed only on Apply. */
export type CheckAdvice = { what: string; value: unknown; system: boolean; optional: boolean; say: string };

/** The result of a step in one sentence. */
export function stepResult(step: CheckStep, n: CheckNumbers, heard: string): string {
  switch (step) {
    case "quiet": {
      const r = n.room_db ?? -120;
      if ((n.gated ?? 0) > 0.5) return "Your room: silent between sounds (your microphone cleans the room itself).";
      if (r < -70) return "Your room: very quiet.";
      if (r < -55) return "Your room: quiet.";
      if (r < -45) return "Your room: some noise.";
      return "Your room: noisy.";
    }
    case "voice": {
      const said = heard ? ` I heard: "${heard}".` : "";
      if ((n.clipped ?? 0) > 0.001 || (n.voice_peak_db ?? -120) > -0.5)
        return `Your voice: too loud, it gets cut off.${said}`;
      if ((n.voice_db ?? 0) < -42) return `Your voice: very quiet.${said}`;
      const wake = n.wake === false ? ' I did not catch "Hey Jagnar".' : "";
      return `Your voice: clear.${said}${wake}`;
    }
    case "echo": {
      if (n.echo_fired) return "My voice from your speakers: I still heard a little of myself.";
      const out = Math.round((n.echo_db ?? 0) - (n.echo_left_db ?? 0));
      return out > 3
        ? `My voice from your speakers: ${out} dB of it taken out; I did not hear myself.`
        : "My voice from your speakers: I did not hear myself.";
    }
    case "talk_over":
      return n.over_heard
        ? `Talking over me: I heard you${heard ? `: "${heard}"` : ""}.`
        : "Talking over me: I did not hear you over my voice.";
  }
}

/** The advice that changes something, picked by default: everything but the optional offers. */
export function defaultPicks(advice: CheckAdvice[]): Set<number> {
  const picks = new Set<number>();
  advice.forEach((a, i) => {
    if (changes(a) && !a.optional) picks.add(i);
  });
  return picks;
}

/** Whether this advice changes a setting (the rest is told only). */
export function changes(a: CheckAdvice): boolean {
  return a.what === "mic_level" || a.what === "noise" || a.what === "barge_in";
}

/** What Apply does with the picked advice: Jagnar's own settings, and the system microphone level change if any. */
export function applyPlan(
  advice: CheckAdvice[],
  picked: Set<number>,
): { values: Record<string, unknown>; changeDb: number | null } {
  const values: Record<string, unknown> = {};
  let changeDb: number | null = null;
  advice.forEach((a, i) => {
    if (!picked.has(i)) return;
    if (a.what === "mic_level") {
      const c = (a.value as { change_db?: number } | null)?.change_db;
      if (typeof c === "number") changeDb = c;
    } else if (a.what === "noise" || a.what === "barge_in") {
      values[a.what] = a.value;
    }
  });
  return { values, changeDb };
}

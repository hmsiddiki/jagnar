/**
 * PLAN-ACCOUNT-DEVICES 17/18: the guard. A machine can ask for the account's authenticator code when one of your
 * other devices connects to it; it answers "guard: code needed: …" until the code comes (guard.rs in the core).
 */

/** The start of a guarded machine's answer before the code (and after a wrong one). */
export const GUARD_NEEDED = "guard: code needed";

export type GuardMode = "every" | "session" | "hours";

export interface GuardSetting {
  on: boolean;
  mode: GuardMode;
  hours: number;
}

/** Whether an answer or an away reason asks for the authenticator code. */
export function needsCode(text: string | null | undefined): boolean {
  return !!text && text.startsWith(GUARD_NEEDED);
}

/**
 * An account device picked from Your devices did not open: "show" when it asks for the code (it is shown on its not
 * connected screen, which has the code box), else "list" (the reason goes on the list's error line).
 */
export function deviceTryEnd(error: string | null | undefined): "show" | "list" {
  return needsCode(error) ? "show" : "list";
}

/** The reason to show beside the code box, without the core's marker. */
export function guardWhy(text: string): string {
  const rest = text.startsWith(GUARD_NEEDED) ? text.slice(GUARD_NEEDED.length).replace(/^[:\s]+/, "") : text;
  return rest || "This machine asks for the code from your authenticator app.";
}

/** What was typed, as the core takes it: the digits only. */
export function cleanCode(typed: string): string {
  return typed.replace(/\s+/g, "");
}

/** Whether `typed` is a whole code (6 digits, spaces allowed). */
export function codeReady(typed: string): boolean {
  return /^\d{6}$/.test(cleanCode(typed));
}

/** The setting in one line. */
export function guardText(s: GuardSetting): string {
  if (!s.on) return "Off: your other devices connect without a code.";
  const how =
    s.mode === "every"
      ? "every time they connect"
      : s.mode === "session"
        ? "once per connection session"
        : `once every ${s.hours} hours`;
  return `On: your other devices give the authenticator code ${how}.`;
}

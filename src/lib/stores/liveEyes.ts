// PLAN-LIVE-MODE step 14: screen jobs see through Gemini Live when a Google AI Studio key is set up (Settings, Voice;
// on unless switched off), and the one-time notice a free key gets with the first such job.

/** Where "the notice was read" is kept. */
export const LIVE_NOTICE_KEY = "jagnar.liveEyesNoticeSeen";

export const LIVE_NOTICE =
  "Google sees the screen during screen jobs and may use it to improve its products; a paid Gemini key keeps it out of training.";

/**
 * Whether a screen job is started with "live": the setting on, a Gemini key, and the automatic reader (a reader the
 * user chose by name reads the screen itself).
 */
export function liveEyes(on: boolean, geminiKey: boolean, via: unknown): boolean {
  return on && geminiKey && via === "auto";
}

export function liveNoticeSeen(): boolean {
  try {
    return localStorage.getItem(LIVE_NOTICE_KEY) === "1";
  } catch {
    return false;
  }
}

export function keepLiveNoticeSeen(): void {
  try {
    localStorage.setItem(LIVE_NOTICE_KEY, "1");
  } catch {
    // No storage: shown again next time.
  }
}

/**
 * Whether the chat keeps following new activity after a scroll. Near the bottom it follows; only the reader's own
 * scrolling (wheel, touch, keys, the scroll bar) stops it. A scroll the page makes by itself does not: another chat
 * shown is shorter and the browser pulls the place in, an image that loads grows the chat and the view moves to keep
 * its place. Those once stopped the following, so a screenshot was left cut off with "New activity" below it.
 */
export const NEAR_BOTTOM_PX = 48;
/** A scroll this soon after the reader's input is theirs. */
export const READER_MS = 800;

export function followAfterScroll(follow: boolean, gap: number, byReader: boolean): boolean {
  if (gap < NEAR_BOTTOM_PX) return true;
  return byReader ? false : follow;
}

/** The reader's last input on the chat; a scroll bar held down counts until it is let go. */
export class ReaderInput {
  #at = -Infinity;
  held = false;
  mark(now: number): void {
    this.#at = now;
  }
  recent(now: number): boolean {
    return this.held || now - this.#at < READER_MS;
  }
}

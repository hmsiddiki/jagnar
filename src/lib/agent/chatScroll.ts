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

type Observers = {
  Resize: new (cb: () => void) => { observe(el: Element): void; disconnect(): void };
  Mutation: new (cb: () => void) => { observe(el: Node, opts: MutationObserverInit): void; disconnect(): void };
};

/**
 * Keeps a following chat at the bottom while its rows grow in place: a tool card whose output or screenshot comes in,
 * a card opened, a block of code laid out. Such growth makes no new item, no text change and no scroll event, so the
 * view stayed where it was with the new part below it. Every row is watched for size; rows added later are watched
 * too. Gives back the function that stops the watching.
 */
export function followGrowth(
  el: HTMLElement,
  following: () => boolean,
  observers: Observers = { Resize: ResizeObserver, Mutation: MutationObserver },
): () => void {
  const toBottom = () => {
    if (following() && el.scrollHeight - el.scrollTop - el.clientHeight > 0) el.scrollTop = el.scrollHeight;
  };
  const sizes = new observers.Resize(toBottom);
  const watchRows = () => {
    for (const child of Array.from(el.children)) sizes.observe(child);
  };
  watchRows();
  const rows = new observers.Mutation(() => {
    watchRows();
    toBottom();
  });
  rows.observe(el, { childList: true });
  return () => {
    sizes.disconnect();
    rows.disconnect();
  };
}

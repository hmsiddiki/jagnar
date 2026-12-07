/**
 * Whether the chat keeps following new activity after a scroll. Near the bottom it follows; only the reader moving
 * up stops it. The page moving by itself does not: an image that loads in the chat grows it, and the browser then
 * moves the view to keep its place, which once stopped the following and left "New activity" showing.
 */
export const NEAR_BOTTOM_PX = 48;

export function followAfterScroll(
  follow: boolean,
  s: { top: number; lastTop: number; height: number; client: number },
): boolean {
  if (s.height - s.top - s.client < NEAR_BOTTOM_PX) return true;
  return s.top < s.lastTop - 1 ? false : follow;
}

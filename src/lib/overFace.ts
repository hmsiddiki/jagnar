// Owner's bug (PLAN-LIVE-MODE step 9): the chat's picture viewer opened under the assistant's face. A viewer drawn
// inside the chat is caught in the chat's stacking context, so the face layer (z-index 20, 1000 in full screen) beat
// it whatever its own z-index. Viewers that must cover the whole window go to <body> and sit above every face layer.

/** Above every face layer (AssistantLayer 20 / full screen 1000, the sidebar orb 8); below context menus (1001+). */
export const OVER_FACE_Z = 1000 + 500;

/** Svelte action: moves the node to <body> (out of every stacking context) and takes it away when it goes. */
export function toBody(node: HTMLElement): { destroy(): void } {
  document.body.appendChild(node);
  return { destroy: () => node.remove() };
}

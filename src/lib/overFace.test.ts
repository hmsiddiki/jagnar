import { describe, expect, it, vi } from "vitest";
import { OVER_FACE_Z, toBody } from "./overFace";
import layer from "./components/AssistantLayer.svelte?raw";
import stage from "./components/AssistantStage.svelte?raw";
import faceSrc from "./components/AssistantFace.svelte?raw";
import orb from "./components/AssistantOrb.svelte?raw";
import rings from "./components/AssistantRings.svelte?raw";
import chatImage from "./components/ChatImage.svelte?raw";

// Owner's bug, reported many times (PLAN-LIVE-MODE step 9): the chat's picture viewer opened under the big face.
const zs = (text: string) => [...text.matchAll(/z-index:\s*(\d+)/g)].map((m) => Number(m[1]));
const FACE = [layer, stage, faceSrc, orb, rings];

describe("the picture viewer is above the face in every face mode", () => {
  it("sits above every layer of the face (full, docked, mini, auto, full screen, the sidebar orb)", () => {
    const all = FACE.flatMap(zs);
    expect(all).toContain(1000); // the full-screen face
    for (const z of all) expect(z).toBeLessThan(OVER_FACE_Z);
  });

  it("is drawn on <body>, so no stacking context in the chat can hold it under the face", () => {
    const chat = chatImage;
    const viewer = chat.slice(chat.indexOf('class="viewer"'));
    expect(viewer.slice(0, 200)).toMatch(/use:toBody/);
    expect(viewer.slice(0, 200)).toMatch(/style:z-index=\{OVER_FACE_Z\}/);
    // No lower z-index left in its own style that a later edit could fall back to.
    const style = chat.slice(chat.indexOf(".viewer {"));
    expect(zs(style.slice(0, style.indexOf("}")))).toEqual([]);
  });

  it("toBody moves the node to <body> and takes it away at the end", () => {
    const body: unknown[] = [];
    vi.stubGlobal("document", { body: { appendChild: (n: unknown) => body.push(n) } });
    const node = { remove: vi.fn() } as unknown as HTMLElement;
    const a = toBody(node);
    expect(body).toEqual([node]);
    a.destroy();
    expect(node.remove).toHaveBeenCalled();
    vi.unstubAllGlobals();
  });
});

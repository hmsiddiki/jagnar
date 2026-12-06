import { describe, expect, it } from "vitest";
import { encode } from "uqr";
import { qrShape } from "./qr";

const link = "jagnar://pair?code=ABCD-EFGH-JKLM";

/** The squares a path draws, as "x,y" keys. */
function squares(d: string): Set<string> {
  const out = new Set<string>();
  for (const m of d.matchAll(/M(\d+) (\d+)h(\d+)/g)) {
    const [x, y, w] = [Number(m[1]), Number(m[2]), Number(m[3])];
    for (let i = 0; i < w; i++) out.add(`${x + i},${y}`);
  }
  return out;
}

describe("the pairing QR code (mobile step 5)", () => {
  it("draws exactly the code's dark squares, with a quiet border", () => {
    const shape = qrShape(link);
    const { data, size } = encode(link, { ecc: "M", border: 2 });
    expect(shape.size).toBe(size);
    const want = new Set<string>();
    data.forEach((row, y) => row.forEach((dark, x) => dark && want.add(`${x},${y}`)));
    expect(squares(shape.d)).toEqual(want);
    // The border stays light: nothing on the outer two rows and columns.
    for (const k of squares(shape.d)) {
      const [x, y] = k.split(",").map(Number);
      expect(Math.min(x, y)).toBeGreaterThanOrEqual(2);
      expect(Math.max(x, y)).toBeLessThan(size - 2);
    }
  });

  it("a link with an own relay is a bigger code and still fits a phone camera", () => {
    const own = qrShape(`${link}&relay=wss%3A%2F%2Frelay.example.org%3A8443`);
    expect(own.size).toBeGreaterThan(qrShape(link).size);
    expect(own.size).toBeLessThanOrEqual(45);
  });
});

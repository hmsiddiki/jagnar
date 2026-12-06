import { encode } from "uqr";

/** A QR code as one SVG path: `size` squares a side (its quiet border included), `d` draws the dark ones. */
export interface QrShape {
  size: number;
  d: string;
}

/**
 * Draws `text` as a QR code (the phone's pairing link). Drawn here from the code's squares, so nothing a master
 * sends becomes markup in the window; error correction M keeps it readable off a screen with some glare.
 */
export function qrShape(text: string): QrShape {
  const { data, size } = encode(text, { ecc: "M", border: 2 });
  let d = "";
  data.forEach((row, y) => {
    // Runs of dark squares in a row become one rectangle each.
    for (let x = 0; x < row.length; x++) {
      if (!row[x]) continue;
      let end = x;
      while (end + 1 < row.length && row[end + 1]) end++;
      d += `M${x} ${y}h${end - x + 1}v1h${-(end - x + 1)}z`;
      x = end;
    }
  });
  return { size, d };
}

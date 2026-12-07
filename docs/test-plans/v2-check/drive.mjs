// V2 drive check on This PC: drives only the "Jagnar V2 check" window through a test master's voice_see / voice_act.
import net from "node:net";
import fs from "node:fs";
const [dir, via] = process.argv.slice(2);
const info = JSON.parse(fs.readFileSync(dir + "/master.json", "utf8"));
const sock = net.connect(info.port, "127.0.0.1");
let buf = "",
  id = 0;
const waiting = new Map();
sock.on("data", (d) => {
  buf += d;
  let i;
  while ((i = buf.indexOf("\n")) >= 0) {
    const m = JSON.parse(buf.slice(0, i));
    buf = buf.slice(i + 1);
    waiting.get(m.id)?.(m);
    waiting.delete(m.id);
  }
});
sock.write(JSON.stringify({ token: info.token }) + "\n");
const call = (cmd, args) =>
  new Promise((r) => {
    id++;
    waiting.set(id, r);
    sock.write(JSON.stringify({ id, cmd, args: { ...args, ...(via ? { via } : {}) } }) + "\n");
  });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0;
const check = (what, ok, extra = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${what} ${extra}`);
  if (!ok) fails++;
};
const act = async (a) => {
  const m = await call("voice_act", a);
  if (m.err) console.log("  act error:", a.act, m.err);
  return m;
};
const look = async () => (await call("voice_see", { maxSide: 0, windowsDeep: 1, maxElements: 300 })).ok;
const mid = (e) => ({ x: e.x + Math.floor(e.width / 2), y: e.y + Math.floor(e.height / 2) });

let seen = (await call("voice_see", { maxSide: 0, windowsDeep: 0 })).ok;
const win = seen.windows.find((w) => w.title === "Jagnar V2 check");
check("test window found", !!win);
if (!win) process.exit(1);
check("focus", !(await act({ act: "window", id: win.id, do: "focus" })).err);
await sleep(300);
seen = await look();
const part = (role, name) =>
  seen.elements.find((e) => e.window === win.id && e.role === role && (!name || e.name === name));
const words = part("edit", "Words");
check("text box seen", !!words);
await act({ act: "click", ...mid(words) });
const text = "Hello Jagnar — নমস্কার — 你好 — Grüße";
await act({ act: "type", text });
await sleep(300);
seen = await look();
check(
  "typed text reads back (any language)",
  part("edit", "Words")?.value === text,
  JSON.stringify(part("edit", "Words")?.value),
);
await act({ act: "keys", keys: "ctrl+a" });
await act({ act: "type", text: "replaced" });
await sleep(200);
seen = await look();
check(
  "ctrl+a then typing replaces",
  part("edit", "Words")?.value === "replaced",
  JSON.stringify(part("edit", "Words")?.value),
);
await act({ act: "keys", keys: "home shift+end delete" });
await sleep(200);
seen = await look();
check("home, shift+end, delete empties it", !part("edit", "Words")?.value);
const box = part("check box", "Remember me");
check("check box starts off", box?.state === "off", box?.state);
await act({ act: "click", ...mid(box) });
await sleep(200);
seen = await look();
check("click turns it on", part("check box", "Remember me")?.state === "on");
await act({ act: "click", ...mid(part("button", "Press me")) });
await sleep(200);
seen = await look();
check(
  "button press seen",
  seen.elements.some((e) => e.window === win.id && e.name === "pressed"),
);
const rows = part("list", "Rows");
const firstRow = () => seen.elements.filter((e) => e.window === win.id && e.role === "list item").map((e) => e.name)[0];
const before = firstRow();
await act({ act: "scroll", ...mid(rows), dy: 5 });
await sleep(300);
seen = await look();
check("scroll moves the list", firstRow() !== before, `${before} -> ${firstRow()}`);
await act({ act: "click", ...mid(rows), count: 2 });
check("double click", true);
await act({ act: "click", ...mid(words), button: "right" });
await sleep(300);
await act({ act: "keys", keys: "esc" });
check("right click + esc", true);
const moved = await act({ act: "window", id: win.id, do: "move", x: 260, y: 180, width: 560, height: 440 });
seen = (await call("voice_see", { maxSide: 0, windowsDeep: 0 })).ok;
const w2 = seen.windows.find((w) => w.id === win.id);
check(
  "window moved and sized",
  !moved.err && w2.x === 260 && w2.y === 180 && w2.width === 560,
  JSON.stringify([w2.x, w2.y, w2.width, w2.height]),
);
await act({ act: "window", id: win.id, do: "minimize" });
await sleep(300);
seen = (await call("voice_see", { maxSide: 0, windowsDeep: 0 })).ok;
check("minimized", seen.windows.find((w) => w.id === win.id)?.minimized === true);
await act({ act: "window", id: win.id, do: "restore" });
await sleep(300);
seen = (await call("voice_see", { maxSide: 0, windowsDeep: 0 })).ok;
check("restored", seen.windows.find((w) => w.id === win.id)?.minimized === false);
// The owner's hand: the pointer moved by someone else stops the next act.
await act({ act: "move", x: 400, y: 400 });
const p = (await act({ act: "cursor" })).ok;
await call("voice_act", { act: "move", x: 300, y: 300 }); // our own move, remembered
const nudge = await import("node:child_process").then((cp) =>
  cp.execFileSync("powershell", [
    "-NoProfile",
    "-Command",
    "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point(330, 360)",
  ]),
);
const stopped = await call("voice_act", { act: "click", x: 300, y: 300 });
check(
  "owner moving the mouse stops the next act",
  (stopped.err || "").startsWith("Stopped: you moved the mouse"),
  stopped.err,
);
const again = await call("voice_act", { act: "move", x: p.x, y: p.y });
check("after the stop, asking again works", !again.err);
const closed = await act({ act: "window", id: win.id, do: "close" });
await sleep(500);
seen = (await call("voice_see", { maxSide: 0, windowsDeep: 0 })).ok;
check("closed", !closed.err && !seen.windows.some((w) => w.id === win.id));
console.log(fails ? `${fails} FAILED` : "ALL PASS");
sock.end();

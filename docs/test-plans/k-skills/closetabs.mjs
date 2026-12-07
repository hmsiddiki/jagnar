// Closes the browser tabs this check opened (titles of the k-skills test pages only), one at a time.
import net from "node:net";
import fs from "node:fs";
const [dir, wid] = process.argv.slice(2);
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
  }
});
sock.write(JSON.stringify({ token: info.token }) + "\n");
const call = (cmd, args) =>
  new Promise((r) => {
    id++;
    waiting.set(id, r);
    sock.write(JSON.stringify({ id, cmd, args }) + "\n");
  });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const mine = /^(Test shop: weekly order|SENT \{"name":"Test Customer"|SIGNED IN ok as test-user|Test site: sign in)/;
for (let n = 0; n < 20; n++) {
  await call("voice_act", { act: "window", id: Number(wid), do: "focus" });
  await sleep(400);
  const s = (await call("voice_see", { maxSide: 0, windowsDeep: 1, maxElements: 400 })).ok;
  const t = s.elements.find((e) => e.role === "tab item" && mine.test(e.name));
  if (!t) {
    console.log("no test tabs left");
    break;
  }
  await call("voice_act", { act: "click", x: t.x + Math.round(t.width / 2), y: t.y + Math.round(t.height / 2) });
  await sleep(500);
  const front = (await call("voice_see", { maxSide: 0, windowsDeep: 0 })).ok.windows.find((w) => w.focused);
  if (!front || !mine.test(front.title)) {
    console.log("stopped: the front tab is not a test tab:", front?.title);
    break;
  }
  await call("voice_act", { act: "keys", keys: "ctrl+w" });
  console.log("closed", t.name.slice(0, 60));
  await sleep(600);
}
sock.end();

// Focuses a window by id through a test master and lists its tab items.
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
console.log(JSON.stringify(await call("voice_act", { act: "window", id: Number(wid), do: "focus" })));
await new Promise((r) => setTimeout(r, 1000));
const s = (await call("voice_see", { maxSide: 0, windowsDeep: 1, maxElements: 400 })).ok;
console.log(s.windows[0].title);
for (const e of s.elements.filter((e) => e.role === "tab item" || /address/i.test(e.name)))
  console.log(`  ${e.role} | ${e.name} | ${e.value}`);
sock.end();

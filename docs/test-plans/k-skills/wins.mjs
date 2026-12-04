// Opens a URL through a test master (optional) and lists the windows' titles.
import net from "node:net";
import fs from "node:fs";
const [dir, url] = process.argv.slice(2);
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
if (url) {
  console.log(JSON.stringify(await call("voice_act", { act: "open", what: "url", target: url })));
  await new Promise((r) => setTimeout(r, 4000));
}
const s = (await call("voice_see", { maxSide: 0, windowsDeep: 0 })).ok;
for (const w of s.windows) console.log(`${w.focused ? "*" : " "} ${w.id} ${w.app} | ${w.title}`);
sock.end();

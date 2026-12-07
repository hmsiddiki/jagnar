// Calls a test master directly (a link without "from", as another master's link) and prints short answers.
import net from "node:net";
import fs from "node:fs";
const [dir, ...calls] = process.argv.slice(2);
const info = JSON.parse(fs.readFileSync(dir + "/master.json", "utf8"));
const sock = net.connect(info.port, "127.0.0.1");
let buf = "",
  id = 0;
const waiting = new Map();
sock.on("data", (d) => {
  buf += d;
  let i;
  while ((i = buf.indexOf("\n")) >= 0) {
    const line = buf.slice(0, i);
    buf = buf.slice(i + 1);
    const m = JSON.parse(line);
    if (waiting.has(m.id)) {
      waiting.get(m.id)(m);
      waiting.delete(m.id);
    }
  }
});
const call = (cmd, args) =>
  new Promise((r) => {
    id++;
    waiting.set(id, r);
    sock.write(JSON.stringify({ id, cmd, args }) + "\n");
  });
sock.write(JSON.stringify({ token: info.token }) + "\n");
for (const c of calls) {
  const [cmd, json] = c.split("=");
  const t = Date.now();
  const m = await call(cmd, JSON.parse(json));
  const ok = m.ok ? JSON.stringify(m.ok, (k, v) => (k === "png" ? `<png ${v.length}>` : v)).slice(0, 400) : "";
  console.log(cmd, json, `${Date.now() - t} ms`, m.err ? "ERR " + m.err : ok);
}
sock.end();

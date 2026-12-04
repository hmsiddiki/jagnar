// Prints the Inbox items of a test master (title, status, answer, source).
import net from "node:net";
import fs from "node:fs";
const [dir] = process.argv.slice(2);
const info = JSON.parse(fs.readFileSync(dir + "/master.json", "utf8"));
const sock = net.connect(info.port, "127.0.0.1");
let buf = "";
sock.on("data", (d) => {
  buf += d;
  const i = buf.indexOf("\n");
  if (i < 0) return;
  const m = JSON.parse(buf.slice(0, i));
  if (m.id !== 1) return;
  for (const x of m.ok)
    console.log(`${x.status} | ${x.title} | answer ${JSON.stringify(x.answer)} | ${JSON.stringify(x.source)}`);
  sock.end();
});
sock.write(JSON.stringify({ token: info.token }) + "\n");
sock.write(JSON.stringify({ id: 1, cmd: "inbox_list", args: {} }) + "\n");

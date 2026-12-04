// Prints the front window and its parts (names, roles, values) from a test master.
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
  if (!m.ok) return;
  if (m.id !== 1) return;
  const s = m.ok;
  console.log(
    s.windows
      .slice(0, 4)
      .map((w) => `${w.focused ? "*" : " "} ${w.title} (${w.app})`)
      .join("\n"),
  );
  for (const e of s.elements.slice(0, 80))
    console.log(
      `  ${e.role} | ${e.name} | ${String(e.value ?? "").slice(0, 60)}${e.focused ? " [focus]" : ""}${e.password ? " [pw]" : ""}`,
    );
  sock.end();
});
sock.write(JSON.stringify({ token: info.token }) + "\n");
sock.write(JSON.stringify({ id: 1, cmd: "voice_see", args: { maxSide: 0, windowsDeep: 1, maxElements: 300 } }) + "\n");

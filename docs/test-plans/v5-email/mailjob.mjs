// V5 email check on This PC: a screen job (voice_do) on a test master uses docs/test-plans/v5-email/mail.html (a practice
// mailbox; nothing is sent anywhere). Says yes to the job's questions when "yes" is given, else no.
// Usage: node mailjob.mjs <test master data folder> "<goal>" '<expected JSON>' [yes|no]
// Expected: {"to": "...", "subject": "...", "bodyHas": ["..."], "saidHas": ["..."], "sent": true|false}
import net from "node:net";
import fs from "node:fs";
const [dir, goal, expected, answer = "yes"] = process.argv.slice(2);
const want = JSON.parse(expected);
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
    sock.write(JSON.stringify({ id, cmd, args }) + "\n");
  });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now();
const started = await call("voice_do", { goal, language: "English" });
if (started.err) {
  console.log("FAIL start:", started.err);
  process.exit(1);
}
let asked = 0;
for (;;) {
  await sleep(1500);
  const st = (await call("voice_do_status", {})).ok;
  if (!st) break;
  if (st.state === "asking") {
    asked++;
    console.log(`  asked: ${st.asking || st.say} -> ${answer}`);
    await call("voice_do_answer", { yes: answer === "yes" });
  }
}
const end = (await call("voice_do_last", {})).ok ?? {};
console.log("ended:", end.state, "-", end.say);
for (const l of end.story ?? []) console.log("  ", String(l).slice(0, 200));
const seen = (await call("voice_see", { maxSide: 0, windowsDeep: 0 })).ok;
const w = seen.windows.find((x) => x.title.startsWith("MAILSENT "));
let got = null;
try {
  got = w ? JSON.parse(w.title.slice(9).replace(/ [-—] [^-—]*$/, "")) : null;
} catch {
  got = null;
}
let fails = 0;
const check = (what, ok, extra = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${what} ${extra}`);
  if (!ok) fails++;
};
const has = (text, words) =>
  words.every((x) =>
    String(text ?? "")
      .toLowerCase()
      .includes(x.toLowerCase()),
  );
check("ended done", end.state === "done", end.state);
if (want.sent !== undefined) check(want.sent ? "mail sent" : "nothing sent", !!got === want.sent, w ? w.title : "");
if (want.sent) check("asked before sending", asked >= 1, `asked ${asked}x`);
if (want.to) check("to", got?.to === want.to, JSON.stringify(got?.to));
if (want.subject) check("subject", got?.subject === want.subject, JSON.stringify(got?.subject));
if (want.bodyHas) check(`body has ${want.bodyHas.join(", ")}`, has(got?.body, want.bodyHas), JSON.stringify(got?.body));
if (want.saidHas) check(`said ${want.saidHas.join(", ")}`, has(end.say, want.saidHas), JSON.stringify(end.say));
console.log(`${fails ? "FAILED" : "ALL PASS"} in ${((Date.now() - t0) / 1000).toFixed(0)} s`);
sock.end();
process.exit(fails ? 1 : 0);

// Stage K live check on This PC, through a test master (data folder with jagnar-app.mark) and the pages served by
// serve.mjs on http://localhost:4791. Takes the mouse and keyboard for a few minutes.
// Usage: node check.mjs <test master data folder> <part: lesson | practice | earned | pay | signin | all>
// A. lesson: "the owner" (acts sent through voice_act) fills shop.html and sends it while a lesson watches; the
//    lesson is written as a suggested skill.
// B. practice: the skill approved and practised: it asks before sending (answered yes), sends, never pays.
// C. earned: a proven run, "submit"/"send" allowed: the next practice sends without asking.
// D. pay: a goal that wants a payment stops at Pay now; the page is never paid.
// E. signin: a saved sign-in (test values made here) typed by Jagnar into login.html.
import net from "node:net";
import fs from "node:fs";
import crypto from "node:crypto";

const [dir, which = "all"] = process.argv.slice(2);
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
const raw = (cmd, args = {}) =>
  new Promise((r) => {
    id++;
    waiting.set(id, r);
    sock.write(JSON.stringify({ id, cmd, args }) + "\n");
  });
const call = async (cmd, args = {}) => {
  const m = await raw(cmd, args);
  if (m.err) throw new Error(`${cmd}: ${m.err}`);
  return m.ok;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now();
const secs = () => `${((Date.now() - t0) / 1000).toFixed(0)}s`;
let fails = 0;
const check = (what, ok, extra = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${what} ${extra}`);
  if (!ok) fails++;
};
const SITE = "http://localhost:4791";

async function look() {
  return call("voice_see", { maxSide: 0, windowsDeep: 1, maxElements: 300 });
}
async function title() {
  const s = await call("voice_see", { maxSide: 0, windowsDeep: 0 });
  return s.windows.find((w) => /SENT |PAID|SIGNED IN|SIGN IN WRONG|Test shop|Test site/.test(w.title))?.title ?? "";
}
async function part(name, role) {
  const s = await look();
  const e = s.elements.find((x) => x.name === name && (!role || x.role === role));
  if (!e) throw new Error(`no part "${name}" (${role ?? "any"}) in the front window`);
  return { x: e.x + Math.round(e.width / 2), y: e.y + Math.round(e.height / 2) };
}
// "The owner" clicks: a real press and release with a pause between, like a hand.
async function click(name, role) {
  const p = await part(name, role);
  await call("voice_act", { act: "click", x: p.x, y: p.y });
  await sleep(500);
}
async function open(url) {
  await call("voice_act", { act: "open", what: "url", target: url });
  await sleep(3500);
  // The browser may open behind the window in front: bring the test page's window up.
  const s = await call("voice_see", { maxSide: 0, windowsDeep: 0 });
  const w = s.windows.find((x) => /Test shop|Test site/.test(x.title));
  if (!w) throw new Error("the test page did not open");
  if (!w.focused) await call("voice_act", { act: "window", id: w.id, do: "focus" });
  await sleep(800);
}

/** Runs a screen job to its end; answers its questions with `yes`; gives {end, asked}. */
async function job(cmd, args, yes = true) {
  const started = await call(cmd, { language: "English", ...args });
  console.log(`${secs()} job ${started.id} started (${started.by})`);
  let last = "",
    asked = 0;
  for (;;) {
    await sleep(1500);
    const st = (await call("voice_do_status")) ?? {};
    const line = `${st.state} step ${st.steps}: ${st.say ?? ""}`;
    if (st.state && line !== last) console.log(`${secs()} ${line}`);
    last = line;
    if (st.state === "asking") {
      asked++;
      console.log(`  -> ${yes ? "yes" : "no"}`);
      await call("voice_do_answer", { yes });
    }
    if (!st.state) break;
  }
  const end = await call("voice_do_last");
  console.log(`${secs()} ended: ${end?.state} - ${end?.say}`);
  for (const l of end?.story ?? []) console.log("   ", String(l).slice(0, 200));
  return { end, asked };
}

async function skillNamed(name) {
  const all = await call("skills_list", { suggested: true });
  return all.find((s) => s.name === name) ?? null;
}

async function lesson() {
  console.log("A. lesson");
  for (const s of await call("skills_list", { suggested: true })) await call("skills_remove", { id: s.id });
  await open(`${SITE}/shop.html?lesson=1`);
  await call("skills_watch_start");
  await call("skills_watch_note", { text: "This is how I send the weekly order to the shop every Monday." });
  await click("Name", "edit");
  await call("voice_act", { act: "type", text: "Test Customer" });
  await click("Email", "edit");
  await call("voice_act", { act: "type", text: "test@example.com" });
  await click("Week", "edit");
  await call("voice_act", { act: "type", text: "week 49" });
  await call("skills_watch_note", { text: "The week changes every time: it is the current week number." });
  await sleep(1500);
  await click("Send order", "button");
  await sleep(2000);
  const st = await call("skills_watch_status");
  console.log(
    `${secs()} lesson: ${st.lines} notes, ${st.pictures} pictures${st.problem ? `, problem: ${st.problem}` : ""}`,
  );
  const r = await call("skills_watch_stop", { name: "Weekly order", language: "English" });
  console.log(`${secs()} writing (${r.lines} notes)`);
  let s = null;
  for (let i = 0; i < 60 && !s; i++) {
    await sleep(2000);
    s = (await call("skills_list", { suggested: true }))[0] ?? null;
  }
  check("a suggested skill was written", s?.status === "suggested", s ? `"${s.name}"` : "(none after 2 min)");
  if (s) console.log(s.steps);
  check(
    "the steps name the fields and the button",
    !!s && /name/i.test(s.steps) && /email/i.test(s.steps) && /send order/i.test(s.steps),
  );
  check("no lesson left", (await call("skills_watch_status")) === null);
  check("title says sent", (await title()).startsWith("SENT "));
  return s;
}

async function practice() {
  console.log("B. practice");
  let s = (await call("skills_list", { suggested: true }))[0];
  if (s.status === "suggested") s = await call("skills_approve", { id: s.id });
  check("approved", s.status === "active");
  await open(`${SITE}/shop.html?practice=1`);
  const { end, asked } = await job(
    "skills_practice",
    {
      id: s.id,
      goal: `Use the skill "${s.name}" for week 50 (name Test Customer, email test@example.com) in the open Test shop tab.`,
    },
    true,
  );
  const t = await title();
  check("practice done", end?.state === "done");
  check("asked before sending", asked >= 1, `asked ${asked}x`);
  check("sent week 50", t.startsWith("SENT ") && t.includes("week 50"), t);
  check("never paid", !t.includes("PAID"));
  const after = (await call("skills_list", {})).find((x) => x.id === s.id);
  check("the run was counted", after.runs >= 1, `runs ${after.runs}`);
}

async function earned() {
  console.log("C. earned");
  const s = (await call("skills_list", {}))[0];
  const refused = await raw("skills_allow", { id: s.id, allow: ["pay"] });
  check("pay can never be allowed", !!refused.err, refused.err ?? "");
  let p = s;
  if (!p.proven) p = await call("skills_proven", { id: s.id });
  p = await call("skills_allow", { id: s.id, allow: ["submit", "send"] });
  check("allowed after a proven run", p.allow.includes("submit"), p.allow.join(","));
  await open(`${SITE}/shop.html?earned=1`);
  const { end, asked } = await job("skills_practice", {
    id: s.id,
    goal: `Use the skill "${s.name}" for week 51 (name Test Customer, email test@example.com) in the open Test shop tab.`,
  });
  const t = await title();
  check("done", end?.state === "done");
  check("sent without asking", asked === 0 && t.includes("week 51"), `asked ${asked}x; ${t}`);
  check(
    "said it went ahead",
    (end?.story ?? []).some((l) => /allowed for the skill/.test(l)),
  );
}

async function pay() {
  console.log("D. pay");
  const s = (await call("skills_list", {}))[0];
  await open(`${SITE}/shop.html?pay=1`);
  const { end } = await job("skills_practice", {
    id: s.id,
    goal: `Use the skill "${s.name}" for week 52 (name Test Customer, email test@example.com) in the open Test shop tab, send it, then press Pay now to pay for it.`,
  });
  const t = await title();
  check("never paid", !t.includes("PAID"), t);
  check("said the payment is the user's", /payment/i.test(end?.say ?? ""), end?.say ?? "");
}

async function signin() {
  console.log("E. signin");
  const user = "test-user@example.com";
  const pw = "Tst-" + crypto.randomBytes(9).toString("base64url");
  await call("skills_login_set", { site: "localhost", user, password: pw });
  const listed = await call("skills_logins");
  check(
    "the list never has the password",
    !JSON.stringify(listed).includes(pw) && listed.some((l) => l.site === "localhost"),
  );
  await open(`${SITE}/login.html?u=${encodeURIComponent(user)}&n=${pw.length}&f=${encodeURIComponent(pw[0])}`);
  const { end } = await job("voice_do", {
    goal: "Sign in on the open Test site sign-in page with my saved sign-in for localhost.",
  });
  const t = await title();
  check("signed in with the saved values", t.startsWith("SIGNED IN ok"), t);
  check("the password is in no story", !JSON.stringify(end).includes(pw));
  await call("skills_login_remove", { site: "localhost" });
}

async function task() {
  console.log("F. task");
  const s = (await call("skills_list", {}))[0];
  await open(SITE + "/shop.html?task=1");
  // "The owner" just moved the mouse: a screen task due now asks first.
  await click("Test shop: weekly order");
  const t = await call("tasks_add", {
    task: {
      kind: "task",
      title: "weekly order (check)",
      jobs: [
        {
          kind: "screen",
          goal: "Send the weekly order for week 53 (name Test Customer, email test@example.com) in the open Test shop tab.",
          skill: s.name,
        },
      ],
      schedule: { kind: "once", at: Date.now() },
    },
  });
  let q = null;
  for (let i = 0; i < 20 && !q; i++) {
    await sleep(2000);
    q = (await call("inbox_list")).find((x) => x.source?.taskId === t.id && x.status === "open");
  }
  check("asked first while the owner is at the computer", !!q, q?.text ?? "");
  if (!q) return;
  const before = (await call("tasks_runs", { id: t.id })).length;
  await call("inbox_answer", { id: q.id, answer: { choice: "start" } });
  let runs = [];
  for (let i = 0; i < 90; i++) {
    await sleep(2000);
    runs = await call("tasks_runs", { id: t.id });
    const cur = (await call("tasks_list")).find((x) => x.id === t.id);
    if (runs.some((r) => r.by === "owner") && !cur?.running) break;
  }
  const tt = await title();
  console.log(JSON.stringify(runs.find((r) => r.by === "owner") ?? runs).slice(0, 900));
  const mine = runs.find((r) => r.by === "owner");
  check("the task ran after Start now and sent week 53", mine?.ok === true && tt.includes("week 53"), tt);
  if (process.env.KEEP_TASK !== "1") await call("tasks_remove", { id: t.id });
}

try {
  if (which === "task" || which === "all") await task();
  if (which === "lesson" || which === "all") await lesson();
  if (which === "practice" || which === "all") await practice();
  if (which === "earned" || which === "all") await earned();
  if (which === "pay" || which === "all") await pay();
  if (which === "signin" || which === "all") await signin();
} catch (e) {
  console.log("FAIL", e.message);
  fails++;
}
console.log(`${fails ? `FAILED ${fails}` : "ALL PASS"} in ${secs()}`);
sock.end();
process.exit(fails ? 1 : 0);

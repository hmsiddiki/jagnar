#!/usr/bin/env node
// O1-K: one knowledge release from the jagnar-brain workspace, separate from app releases.
//
//   node scripts/release-knowledge.mjs <jagnar-brain folder> [--dry-run] [--no-post]
//
// 1. Puts the release together and checks every part with the app's own checks (jagnar-knowledge build).
// 2. Its version must be newer than the one on download.jagnar.com (no machine ever goes back to an older one).
// 3. The baseline with the new knowledge: the run scenarios and knowledge tests run with its smart responses
//    (JAGNAR_TEST_KNOWLEDGE); a release that makes them fail is refused.
// 4. Signs it on this computer (the key never leaves it: JAGNAR_KNOWLEDGE_KEY, else
//    the publisher folder's knowledge.key, scripts/publisher.mjs) and checks the signature against the key built into Jagnar.
// 5. Keeps the signed copy in the workspace (released/knowledge-<version>.json + .sig); a dry run keeps nothing.
// 6. Puts knowledge2.json + .sig on download.jagnar.com (each checked by SHA-256 from outside) and the short
//    "what's new" post on jagnar.com (category Knowledge). --dry-run stops before this step.
//
// Every release asks the owner before it goes online, like app publishing. JAGNAR_SITE_HOST / JAGNAR_SITE_KEY: the
// server (as sync-channel-to-site.mjs).
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { publisherFile } from "./publisher.mjs";

const args = process.argv.slice(2);
const dry = args.includes("--dry-run");
// --no-post: online on the download site only, no "what's new" post on jagnar.com (the owner's choice per release).
const noPost = args.includes("--no-post");
const brain = args.find((a) => !a.startsWith("--"));
if (!brain || !fs.existsSync(path.join(brain, "release.json"))) {
  console.error("Usage: node scripts/release-knowledge.mjs <jagnar-brain folder> [--dry-run] [--no-post]");
  process.exit(1);
}
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Z]:)/i, "$1")), "..");
const keyFile = publisherFile("JAGNAR_KNOWLEDGE_KEY", "knowledge.key");
const host = process.env.JAGNAR_SITE_HOST || "root@relay.jagnar.com";
const sshKey = process.env.JAGNAR_SITE_KEY || path.join(os.homedir(), ".ssh", "vps_key");
const downloadDir = "/var/www/download.jagnar.com/web/releases";
const privateDir = "/var/www/jagnar.com/private";
const liveUrl = "https://download.jagnar.com/releases/knowledge2.json";
const env = { ...process.env, CARGO_BUILD_JOBS: process.env.CARGO_BUILD_JOBS || "4" };

function run(what, cmd, cmdArgs, extra = {}) {
  console.log(`${what} ...`);
  const r = spawnSync(cmd, cmdArgs, { cwd: root, stdio: "inherit", shell: false, env: { ...env, ...extra } });
  if (r.status !== 0) {
    console.error(`Not released: ${what} failed. Nothing went online.`);
    process.exit(2);
  }
}
const tool = (...a) =>
  run(`jagnar-knowledge ${a[0]}`, "cargo", [
    "run",
    "-q",
    "--manifest-path",
    "src-tauri/Cargo.toml",
    "--bin",
    "jagnar-knowledge",
    "--",
    ...a,
  ]);
const sha = (buf) => crypto.createHash("sha256").update(buf).digest("hex");

// 1. Put together and checked.
const work = fs.mkdtempSync(path.join(os.tmpdir(), "jagnar-knowledge-"));
const file = path.join(work, "knowledge2.json");
tool("build", path.resolve(brain), file);
const release = JSON.parse(fs.readFileSync(file, "utf8"));

// 2. Newer than the published one.
const live = await fetch(liveUrl).then((r) =>
  r.status === 404 ? null : r.ok ? r.json() : Promise.reject(new Error(`${liveUrl} answered ${r.status}`)),
);
if (live && !(release.version > live.version)) {
  console.error(
    `Not released: version ${release.version} is not newer than the published ${live.version}. Raise it in release.json.`,
  );
  process.exit(2);
}

// 3. The baseline with the new knowledge.
for (const filter of ["plan::runner", "knowledge"]) {
  run(
    `Baseline with the new knowledge (${filter})`,
    "cargo",
    ["test", "--lib", "--manifest-path", "src-tauri/Cargo.toml", filter],
    {
      JAGNAR_TEST_KNOWLEDGE: file,
    },
  );
}

// 4. Signed here, and checked against the key Jagnar has built in.
if (!fs.existsSync(keyFile)) {
  console.error(`Not released: the knowledge key is missing: ${keyFile}`);
  process.exit(2);
}
tool("sign", file, keyFile);
tool("verify", file);

const items = summary(release);
if (dry) {
  fs.rmSync(work, { recursive: true, force: true });
  console.log(
    `Dry run: release ${release.version} (${items.join(", ")}) passed every check; nothing was kept or sent.`,
  );
  process.exit(0);
}

// 5. The signed copy in the workspace (a real release only).
const kept = path.join(brain, "released");
fs.mkdirSync(kept, { recursive: true });
fs.copyFileSync(file, path.join(kept, `knowledge-${release.version}.json`));
fs.copyFileSync(`${file}.sig`, path.join(kept, `knowledge-${release.version}.json.sig`));
console.log(`Kept in ${kept}.`);

// 6. Online: the download site, then the post.
const ssh = (cmd) => {
  const r = spawnSync("ssh", ["-i", sshKey, host, cmd], { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" });
  if (r.status !== 0) throw new Error(`ssh failed: ${cmd}`);
  return r.stdout;
};
const scp = (from, to) => {
  const r = spawnSync("scp", ["-q", "-i", sshKey, from, `${host}:${to}`], { stdio: "inherit" });
  if (r.status !== 0) throw new Error(`scp failed: ${from}`);
};
scp(file, `${downloadDir}/knowledge2.json.new`);
scp(`${file}.sig`, `${downloadDir}/knowledge2.json.sig.new`);
ssh(
  `cd ${downloadDir} && chown web24:client0 knowledge2.json.new knowledge2.json.sig.new && chmod 644 knowledge2.json.new knowledge2.json.sig.new && mv -f knowledge2.json.sig.new knowledge2.json.sig && mv -f knowledge2.json.new knowledge2.json`,
);
for (const [name, local] of [
  ["knowledge2.json", file],
  ["knowledge2.json.sig", `${file}.sig`],
]) {
  const got = Buffer.from(
    await (await fetch(`https://download.jagnar.com/releases/${name}`, { cache: "no-store" })).arrayBuffer(),
  );
  if (sha(got) !== sha(fs.readFileSync(local)))
    throw new Error(`${name} on the download site differs from the one signed here.`);
}
console.log(`Online: ${liveUrl} (version ${release.version}), checked from outside.`);
if (noPost) {
  fs.rmSync(work, { recursive: true, force: true });
  console.log(
    `Knowledge ${release.version} released without a post. Every Jagnar takes it with its next update check.`,
  );
  process.exit(0);
}

const post = path.join(work, `knowledge-${release.version}.json`);
fs.writeFileSync(
  post,
  JSON.stringify({ version: release.version, date: release.published, note: release.note, items }),
);
scp(path.join(root, "scripts", "site", "add-knowledge-post.php"), `${privateDir}/add-knowledge-post.php`);
scp(post, `${privateDir}/knowledge-${release.version}.json`);
console.log(
  ssh(
    `cd ${privateDir} && chown web23:client0 add-knowledge-post.php knowledge-${release.version}.json && chmod 600 add-knowledge-post.php knowledge-${release.version}.json && sudo -u web23 php8.3 add-knowledge-post.php ${privateDir}/knowledge-${release.version}.json`,
  ).trim(),
);
fs.rmSync(work, { recursive: true, force: true });
console.log(`Knowledge ${release.version} released. Every Jagnar takes it with its next update check.`);

function summary(r) {
  const n = (k) => r.parts[k]?.items?.length ?? 0;
  const say = (c, one, many) => (c === 0 ? "" : c === 1 ? `1 ${one}` : `${c} ${many}`);
  return [
    say(n("guides"), "setup guide", "setup guides"),
    say(n("freeProviders"), "free provider", "free providers"),
    say(n("localModels"), "local model", "local models"),
    say(n("modelNotes"), "model note", "model notes"),
    say(n("modelStrength"), "model strength", "model strengths"),
    say(n("claudeModels"), "Claude model", "Claude models"),
    say(n("paidRoles"), "paid agent's voice roles", "paid agents' voice roles"),
    say(n("responses"), "smart response", "smart responses"),
    say(n("relays"), "relay", "relays"),
  ].filter(Boolean);
}

#!/usr/bin/env node
// O1 d: puts the update channel on jagnar.com's download site, beside the releases:
//
//   https://download.jagnar.com/releases/latest.json          what installed copies read
//   https://download.jagnar.com/releases/<version>/...         the builds (the same files the Download page offers)
//   https://download.jagnar.com/releases/relays.json, jagnar-relay-kit-linux-x86_64.tar.gz, knowledge.json (+ .sig)
//
//   node scripts/sync-channel-to-site.mjs [--dry-run]
//
// Run after scripts/publish-update.mjs (and publish-relays.mjs / publish-relay-kit.mjs), with the same yes from the
// owner. The channel is still written to its old folder first (copies from before the move read it at qlopy.top);
// this copies what that folder holds now. Each build is stored once: a version folder that is already there (the
// website's release step may have put it up) is only checked, a file in it that differs stops everything (files of a
// version never change). latest.json goes in last, so no copy is told about a file that is not there yet. Version
// folders other than the new one, the one the previous latest.json named and any jagnar.com/download offers (the release
// post is optional, so the page may offer an older version) are removed (old versions are not kept;
// a download under way finishes). Every file is checked by SHA-256 on the server, and from outside at the end.
//
// JAGNAR_UPDATES_DIR: the channel folder (as publish-update.mjs); JAGNAR_SITE_HOST (root@relay.jagnar.com, the same
// server basevm376) and JAGNAR_SITE_KEY (~/.ssh/vps_key): the server; JAGNAR_SITE_DIR: the releases folder there.
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { channelDir as channelFolder, channelUrl } from "./publisher.mjs";

const dry = process.argv.includes("--dry-run");
const channelDir = channelFolder();
const oldBase = channelUrl;
const siteBase = "https://download.jagnar.com/releases";
const host = process.env.JAGNAR_SITE_HOST || "root@relay.jagnar.com";
const key = process.env.JAGNAR_SITE_KEY || path.join(os.homedir(), ".ssh", "vps_key");
const siteDir = process.env.JAGNAR_SITE_DIR || "/var/www/download.jagnar.com/web/releases";
const owner = "web24:client0";

const latest = JSON.parse(fs.readFileSync(path.join(channelDir, "latest.json"), "utf8"));
const version = latest.version;
if (!/^\d+\.\d+\.\d+$/.test(version ?? "")) throw new Error(`latest.json has no version: ${version}`);
const sha = (buf) => crypto.createHash("sha256").update(buf).digest("hex");

// The builds, into releases/<version>/.
const builds = [];
for (const [name, p] of Object.entries(latest.platforms ?? {})) {
  if (!p.url?.startsWith(oldBase + "/")) throw new Error(`${name}: ${p.url} is not on the channel ${oldBase}`);
  const file = p.url.slice(oldBase.length + 1);
  for (const f of [file, file + ".sig"]) {
    const from = path.join(channelDir, f);
    if (!fs.existsSync(from)) throw new Error(`${name}: ${f} is not in ${channelDir}`);
    builds.push([f, from]);
  }
  p.url = `${siteBase}/${version}/${file}`;
}
// Beside them, in releases/: the free relay list and the relay kit (channel folder), the knowledge file (one up).
const shared = [];
for (const f of ["relays.json", "jagnar-relay-kit-linux-x86_64.tar.gz"]) {
  for (const g of [f, f + ".sig"])
    if (fs.existsSync(path.join(channelDir, g))) shared.push([g, path.join(channelDir, g)]);
}
for (const f of ["knowledge.json", "knowledge.json.sig"]) {
  const p = path.join(channelDir, "..", f);
  if (fs.existsSync(p)) shared.push([f, p]);
}

const work = fs.mkdtempSync(path.join(os.tmpdir(), "jagnar-site-channel-"));
const latestText = JSON.stringify(latest, null, 2) + "\n";
fs.writeFileSync(path.join(work, "latest.json"), latestText);
// SHA256SUMS of the version folder (as the website's release step makes it), and the list for the shared files.
const sums = builds.map(([f, from]) => `${sha(fs.readFileSync(from))}  ${f}`);
fs.writeFileSync(path.join(work, "SHA256SUMS"), sums.join("\n") + "\n");
const top = [...shared.map(([f, from]) => `${sha(fs.readFileSync(from))}  ${f}`), `${sha(latestText)}  latest.json`];
fs.writeFileSync(path.join(work, "top.sha256"), top.join("\n") + "\n");

console.log(`Version ${version} -> ${host}:${siteDir} (${siteBase}/latest.json)`);
for (const [f, from] of builds) console.log(`  ${version}/${f}  ${(fs.statSync(from).size / 1e6).toFixed(1)} MB`);
for (const [f, from] of shared) console.log(`  ${f}  ${(fs.statSync(from).size / 1e6).toFixed(1)} MB`);
if (dry) {
  console.log(`Dry run: nothing sent. latest.json as it would go up: ${path.join(work, "latest.json")}`);
  process.exit(0);
}

// A dead connection ends a copy after about a minute (a 420-byte copy once hung for good, 2026-12-17).
const ssh = [
  "-o",
  "BatchMode=yes",
  "-o",
  "ConnectTimeout=15",
  "-o",
  "ServerAliveInterval=15",
  "-o",
  "ServerAliveCountMax=4",
  "-i",
  key,
];
const remote = (script) => {
  const r = spawnSync("ssh", [...ssh, host, "bash -s"], {
    input: script,
    encoding: "utf8",
    stdio: ["pipe", "pipe", "inherit"],
  });
  if (r.status !== 0) throw new Error(`on the server: ${r.stdout.trim() || "failed"} (${r.status})`);
  return r.stdout;
};
const send = (from, to) => {
  // scp reads "E:\..." as a host called E: copy from inside the file's folder.
  // Up to three tries: a copy cut short is sent again whole.
  for (let i = 1; ; i++) {
    const r = spawnSync("scp", [...ssh, "-q", path.basename(from), `${host}:${to}`], {
      cwd: path.dirname(from),
      stdio: "inherit",
    });
    if (r.status === 0) return;
    if (i >= 3) throw new Error(`scp ${path.basename(from)} failed`);
    console.log(`  scp ${path.basename(from)} failed, try ${i + 1} of 3`);
  }
};
const vdir = `${siteDir}/${version}`;
const stage = `${siteDir}/.incoming`;
// Which builds are already in the version folder, and do they match?
const there = remote(
  `mkdir -p '${vdir}' && rm -rf '${stage}' && mkdir -p '${stage}' && cd '${vdir}' && (sha256sum -- * 2>/dev/null || true)`,
);
const have = new Map(
  there
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((l) => [l.slice(66).replace(/^\*/, ""), l.slice(0, 64)]),
);
const missing = [];
for (const [f, from] of builds) {
  const want = sha(fs.readFileSync(from));
  if (!have.has(f)) missing.push([f, from]);
  else if (have.get(f) !== want)
    throw new Error(`${version}/${f} is already on the site with other content; files of a version never change`);
}
console.log(
  missing.length
    ? `Sending ${missing.length} build files.`
    : `The ${version} folder already holds every build (checked).`,
);
for (const [f, from] of missing) send(from, `${stage}/${f}`);
for (const [, from] of shared) send(from, `${stage}/${path.basename(from)}`);
for (const f of ["latest.json", "SHA256SUMS", "top.sha256"]) send(path.join(work, f), `${stage}/${f}`);
// The release post is optional (owner, 2026-11-29): the version jagnar.com's Download page offers may be older than
// the update. Its folder is kept, whatever its age; when the page cannot be read, no folder is removed at all.
let linked = null;
try {
  const page = await fetch("https://jagnar.com/download", { cache: "no-store" });
  if (page.ok) {
    linked = [...(await page.text()).matchAll(/download\.jagnar\.com\/releases\/(\d+\.\d+\.\d+)\//g)].map((m) => m[1]);
  }
} catch {}
console.log(
  linked === null
    ? "jagnar.com/download did not answer: no old version folder is removed this time."
    : `The Download page offers ${[...new Set(linked)].join(", ") || "no version"}: kept.`,
);
const keepVersions = [version, ...(linked ?? [])];
const prevVersionScript = `grep -o '"url": *"[^"]*"' '${siteDir}/latest.json' 2>/dev/null | sed -n 's#.*/releases/\\([0-9.]*\\)/.*#\\1#p' | head -1`;
const out = remote(`set -e
prev=$(${prevVersionScript} || true)
cd '${stage}'
for f in ${missing.map(([f]) => `'${f}'`).join(" ")}; do cp -f "$f" '${vdir}/'"$f"; done
[ -f '${vdir}/SHA256SUMS' ] || cp -f SHA256SUMS '${vdir}/SHA256SUMS'
(cd '${vdir}' && sha256sum -c --quiet '${stage}/SHA256SUMS')
for f in ${shared.map(([f]) => `'${f}'`).join(" ")}; do cp -f "$f" '${siteDir}/'"$f.new" && mv -f '${siteDir}/'"$f.new" '${siteDir}/'"$f"; done
cp -f latest.json '${siteDir}/latest.json.new' && mv -f '${siteDir}/latest.json.new' '${siteDir}/latest.json'
(cd '${siteDir}' && sha256sum -c --quiet '${stage}/top.sha256')
for d in ${linked === null ? "" : `'${siteDir}'/*/`}; do
  v=$(basename "$d")
  case " ${[...new Set(keepVersions)].join(" ")} " in *" $v "*) continue;; esac
  [ -n "$prev" ] && [ "$v" = "$prev" ] && continue
  echo "$v" | grep -qE '^[0-9]+\\.[0-9]+\\.[0-9]+$' || continue
  rm -rf -- "$d" && echo "removed old version $v"
done
rm -rf '${stage}'
chown -R ${owner} '${siteDir}' && find '${siteDir}' -type d -exec chmod 755 {} + && find '${siteDir}' -type f -exec chmod 644 {} +
echo "checked on the server"
`);
process.stdout.write(out);
// From outside, as an installed copy sees it.
const res = await fetch(`${siteBase}/latest.json`, { cache: "no-store" });
const seen = res.ok ? await res.json() : null;
if (seen?.version !== version) throw new Error(`${siteBase}/latest.json answers ${res.status} ${seen?.version ?? ""}`);
for (const p of Object.values(seen.platforms)) {
  const h = await fetch(p.url, { method: "HEAD" });
  if (!h.ok) throw new Error(`${p.url} answers ${h.status}`);
}
console.log(`Live: ${siteBase}/latest.json is ${version}, every build answers.`);
fs.rmSync(work, { recursive: true, force: true });

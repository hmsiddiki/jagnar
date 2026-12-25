#!/usr/bin/env node
// Publishes a new version of Jagnar to an update channel (1b).
//
//   node scripts/publish-update.mjs <version> "<what is new>"
//
// Runs on the Mac (the dev machine since 2026-12-06) or on Windows. Private keys stay in the publisher folder
// (scripts/publisher.mjs) and never leave this computer, except the Mac signing identity, which goes to a remote Mac
// build for that build only. Everything is signed here.
//
// 1. Sets the version in tauri.conf.json, package.json and Cargo.toml.
// 2. The Windows installer and the Windows master: built right here on Windows; elsewhere on a Windows machine over ssh
//    from this very tree (JAGNAR_WINDOWS_APP_HOST, user@host; JAGNAR_WINDOWS_APP_KEY, its ssh key;
//    JAGNAR_WINDOWS_APP_DIR, the build folder there, else ~/jagnar-release). JAGNAR_SKIP_WINDOWS=1 leaves them out.
// 3. Copies the builds and their signatures to the channel folder (scripts/publisher.mjs) and writes latest.json there,
//    which installed copies of Jagnar read once scripts/sync-channel-to-site.mjs has put it online.
// 4. M8a: the Linux server master (cargo zigbuild, glibc 2.36; JAGNAR_SKIP_LINUX_MASTER=1 leaves it out).
// 5. L2: the Linux app (linux-x86_64), built on a Linux machine over ssh (JAGNAR_LINUX_APP_HOST, JAGNAR_LINUX_APP_KEY,
//    JAGNAR_LINUX_APP_DIR), or through Jagnar on a linked machine that ssh does not reach (JAGNAR_LINUX_APP_HOST=
//    jagnar:<machine name>; JAGNAR_ON_MASTER: the jagnar-master to ask with). Without JAGNAR_LINUX_APP_HOST it is left out, with a warning.
// 6. MU2: the Mac app (darwin-aarch64): built right here on a Mac, else on JAGNAR_MAC_APP_HOST over ssh
//    (JAGNAR_MAC_APP_KEY, JAGNAR_MAC_APP_DIR), signed with the publisher's own certificate (ms1).
// Steps 2, 4, 5 and 6 build at the same time, each on its own machine (the Linux master and the Mac app both here);
// a failed build stops the publish and the others with it.
import { execSync, spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { linkedMachine, overJagnar } from "./over-jagnar.mjs";
import { channelDir, channelUrl, onWindows, publisherDir, publisherFile } from "./publisher.mjs";

// The app builds running on other machines (see elsewhere): stopped when the publish ends, failed or not.
const running = new Set();
process.on("exit", () => running.forEach((p) => p.kill()));

// `--build <windows|linux|linux-master> <host> <version> <name> <result file>`: one build, run by the publish itself
// as a process of its own so all the builds go at the same time.
const child = process.argv[2] === "--build" ? process.argv.slice(3) : null;
const [version, notes = ""] = child ? [child[2]] : process.argv.slice(2);
if (!/^\d+\.\d+\.\d+$/.test(version ?? "")) {
  console.error('Usage: node scripts/publish-update.mjs <version, for example 0.1.2> "<what is new>"');
  process.exit(1);
}
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Z]:)/i, "$1")), "..");
if (child) {
  const [kind, host, , name, result] = child;
  const built = { windows: windowsApp, linux: linuxApp, "linux-master": linuxMaster }[kind](host, version, name);
  fs.writeFileSync(result, JSON.stringify(built));
  process.exit(0);
}
const keyFile = publisherFile("JAGNAR_UPDATER_KEY", "updater.key");
const outDir = channelDir();
const baseUrl = channelUrl;
if (!fs.existsSync(keyFile)) {
  console.error(`The private update key is missing: ${keyFile}`);
  process.exit(1);
}
const windowsHost = process.env.JAGNAR_WINDOWS_APP_HOST;
if (!onWindows && !windowsHost && !process.env.JAGNAR_SKIP_WINDOWS) {
  console.error(
    "The Windows installer is built on a Windows machine from here: set JAGNAR_WINDOWS_APP_HOST (user@host) and " +
      "JAGNAR_WINDOWS_APP_KEY, or JAGNAR_SKIP_WINDOWS=1 to publish without Windows builds.",
  );
  process.exit(1);
}
// 0. The release rule: Claude Code and its models are current before a release (JAGNAR_RELEASE_ANYWAY=1 skips it).
if (!process.env.JAGNAR_RELEASE_ANYWAY) {
  const problems = await releaseCheck(root);
  if (problems.length) {
    console.error("Not released: first bring these up to date (or set JAGNAR_RELEASE_ANYWAY=1):");
    for (const p of problems) console.error(" - " + p);
    process.exit(2);
  }
}

// 0b. The baseline (owner, 2026-11-28): every test passes or nothing is published. Not skipped by
// JAGNAR_RELEASE_ANYWAY (that one is only for the model check above). The runner's baseline scenarios
// (src-tauri/src/plan/runner/scenarios.rs, "baseline_" and the flows in docs/STABLE-FLOWS.md) are in these suites.
for (const [what, cmd, args, env] of [
  ["Rust tests", "cargo", ["test", "--lib", "--manifest-path", "src-tauri/Cargo.toml"], { CARGO_BUILD_JOBS: "4" }],
  ["window tests", "npx", ["vitest", "run"], {}],
]) {
  console.log(`Baseline: ${what} ...`);
  const r = spawnSync(cmd, args, { cwd: root, stdio: "inherit", shell: true, env: { ...process.env, ...env } });
  if (r.status !== 0) {
    console.error(`Not released: the baseline fell (${what} failed). Fix it first; nothing was changed.`);
    process.exit(3);
  }
}

// 1. The version, everywhere it is written.
const conf = path.join(root, "src-tauri/tauri.conf.json");
const c = JSON.parse(fs.readFileSync(conf, "utf8"));
const previous = c.version;
c.version = version;
fs.writeFileSync(conf, JSON.stringify(c, null, 2) + "\n");
const pkg = path.join(root, "package.json");
fs.writeFileSync(pkg, fs.readFileSync(pkg, "utf8").replace(/("version":\s*")[^"]+(")/, `$1${version}$2`));
const cargo = path.join(root, "src-tauri/Cargo.toml");
fs.writeFileSync(cargo, fs.readFileSync(cargo, "utf8").replace(/^version = "[^"]+"/m, `version = "${version}"`));
console.log(`Version ${previous} -> ${version}`);

// 2. The Windows installer and master, signed with the update key.
execSync(`npx prettier --write "${conf}"`, { cwd: root, stdio: "ignore" });
fs.mkdirSync(outDir, { recursive: true });
const platforms = {};
const masters = [];
const name = `Jagnar_${version}_x64-setup.exe`;
// All the builds start now and go at the same time: Windows and the Linux app on their machines, the Linux master and
// the Mac app here (the master with two jobs, so the two together stay within this computer's memory).
const windowsBuild = !onWindows && windowsHost ? elsewhere("windows", windowsHost, name) : null;
const linuxHost = process.env.JAGNAR_LINUX_APP_HOST;
const linuxName = `Jagnar_${version}_linux.tar.gz`;
const linuxBuild = linuxHost ? elsewhere("linux", linuxHost, linuxName) : null;
// 4. The Linux master (M8a), cross-built right here (see linuxMaster) while the Mac app builds here too.
const linuxMasterBuild = process.env.JAGNAR_SKIP_LINUX_MASTER ? null : elsewhere("linux-master", "local", "");
if (onWindows) {
  execSync(`npx tauri build --config "{\\"bundle\\":{\\"createUpdaterArtifacts\\":true}}"`, {
    cwd: root,
    stdio: "inherit",
    env: {
      ...process.env,
      TAURI_SIGNING_PRIVATE_KEY: fs.readFileSync(keyFile, "utf8").trim(),
      TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.JAGNAR_UPDATER_KEY_PASSWORD ?? "",
    },
  });
  const built = path.join(root, "src-tauri/target/release/bundle/nsis", name);
  fs.copyFileSync(built, path.join(outDir, name));
  fs.copyFileSync(`${built}.sig`, path.join(outDir, `${name}.sig`));
  platforms["windows-x86_64"] = {
    signature: fs.readFileSync(`${built}.sig`, "utf8").trim(),
    url: `${baseUrl}/${name}`,
  };
  masters.push(["master-windows-x86_64", path.join(root, "src-tauri/target/release/jagnar-master.exe"), ".exe"]);
} else if (!windowsHost) {
  console.warn("(No Windows builds this time: JAGNAR_SKIP_WINDOWS is set.)");
}

// 6. MU2: the Mac app (darwin-aarch64): Jagnar.app (its master in Contents/Helpers) packed as a tarball and signed
//    here. Signed with our own certificate, not by Apple: a first install needs "Open Anyway" once; updates replace
//    the bundle. Built right here on a Mac, else on JAGNAR_MAC_APP_HOST; without either it is left out.
const macHost = process.env.JAGNAR_MAC_APP_HOST || (process.platform === "darwin" ? "local" : "");
if (!macHost) {
  console.warn("(No Mac app build this time: JAGNAR_MAC_APP_HOST is not set.)");
} else {
  const out = `Jagnar_${version}_mac.tar.gz`;
  const mac = macApp(macHost, version, out);
  fs.copyFileSync(mac.app, path.join(outDir, out));
  platforms["darwin-aarch64"] = { signature: signFile(path.join(outDir, out)), url: `${baseUrl}/${out}` };
  // The Mac master on its own (a Mac used as a server, without the app): the same program as the one in
  // Jagnar.app, signed by itself; a Mac master updates itself from "master-darwin-aarch64" (master_update.rs).
  masters.push(["master-darwin-aarch64", mac.master, ""]);
  console.log(`Mac app build: ${out}`);
}

// The Linux master, the Windows installer and master and the Linux app (L2), built meanwhile: brought in and signed.
if (linuxMasterBuild) {
  masters.push(["master-linux-x86_64", await linuxMasterBuild, ""]);
} else {
  console.warn("(No Linux master build this time: JAGNAR_SKIP_LINUX_MASTER is set.)");
}
if (windowsBuild) {
  const { installer, master } = await windowsBuild;
  fs.copyFileSync(installer, path.join(outDir, name));
  platforms["windows-x86_64"] = { signature: signFile(path.join(outDir, name)), url: `${baseUrl}/${name}` };
  masters.push(["master-windows-x86_64", master, ".exe"]);
  console.log(`Windows installer: ${name}`);
}
if (!linuxHost) {
  console.warn("(No Linux app build this time: JAGNAR_LINUX_APP_HOST is not set.)");
} else {
  fs.copyFileSync(await linuxBuild, path.join(outDir, linuxName));
  platforms["linux-x86_64"] = { signature: signFile(path.join(outDir, linuxName)), url: `${baseUrl}/${linuxName}` };
  console.log(`Linux app build: ${linuxName}`);
}
for (const [key, file, ext] of masters) {
  if (!fs.existsSync(file)) {
    console.error(`The ${key} build is missing: ${file}`);
    process.exit(1);
  }
  const out = `jagnar-master_${version}_${key.replace(/^master-/, "")}${ext}`;
  fs.copyFileSync(file, path.join(outDir, out));
  platforms[key] = { signature: signFile(path.join(outDir, out)), url: `${baseUrl}/${out}` };
  console.log(`Master build ${key}: ${out}`);
}

const latest = {
  version,
  notes: notes || `Jagnar ${version}`,
  pub_date: new Date().toISOString(),
  platforms,
};
fs.writeFileSync(path.join(outDir, "latest.json"), JSON.stringify(latest, null, 2) + "\n");
console.log(`Published version ${version} and latest.json to ${outDir}`);
// The update goes live with the next step; the release post on jagnar.com only when the owner wanted it too
// (docs/PUBLISH-TO-SITE.md).
console.log(
  "Next: node scripts/sync-channel-to-site.mjs (puts the update online); the release post on jagnar.com only if asked for (docs/PUBLISH-TO-SITE.md).",
);

/**
 * The Linux master (M8a) for glibc 2.36, so it runs on older servers too (a Linux machine's own build would need its
 * newer glibc): cross-built on this computer with cargo zigbuild, zig from JAGNAR_ZIG_DIR (else where it is installed
 * here). Two jobs only: the Mac app builds here at the same time. Answers the built file.
 */
function linuxMaster() {
  const target = "x86_64-unknown-linux-gnu";
  const zig =
    process.env.JAGNAR_ZIG_DIR ||
    (onWindows ? "E:/DevTools/zig/zig-windows-x86_64-0.13.0" : path.join(os.homedir(), ".local", "zig"));
  execSync(`cargo zigbuild --release --no-default-features --bin jagnar-master --target ${target}.2.36 -j 2`, {
    cwd: path.join(root, "src-tauri"),
    stdio: "inherit",
    env: { ...process.env, PATH: `${zig}${path.delimiter}${process.env.PATH}` },
  });
  return path.join(root, `src-tauri/target/${target}/release/jagnar-master`);
}

/**
 * Runs one build as a process of its own (`--build`), its output shown as it comes, and answers what it built. A failed build stops the publish; the other builds still running are stopped with it.
 */
function elsewhere(kind, host, name) {
  const result = path.join(os.tmpdir(), `jagnar-build-${kind}-${process.pid}.json`);
  fs.rmSync(result, { force: true });
  const p = spawn(process.execPath, [process.argv[1], "--build", kind, host, version, name, result], {
    cwd: root,
    stdio: "inherit",
  });
  running.add(p);
  return new Promise((resolve) => {
    p.on("exit", (code) => {
      running.delete(p);
      if (code !== 0 || !fs.existsSync(result)) {
        console.error(`Not released: the ${kind} build failed.`);
        process.exit(1);
      }
      resolve(JSON.parse(fs.readFileSync(result, "utf8")));
    });
  });
}

/**
 * A build machine: over ssh (`user@host`, with its key), or this computer itself ("local", its home folder standing
 * in for the remote one). put/get move files between `work` and the machine's home folder; run runs a command there.
 */
function machine(host, key, work, what) {
  const fail = (cmd) => {
    console.error(`The ${what} build failed (${cmd}).`);
    process.exit(1);
  };
  if (host === "local") {
    return {
      put: (file, to = path.basename(file)) => fs.copyFileSync(path.join(work, file), path.join(os.homedir(), to)),
      get: (file) => fs.copyFileSync(path.join(os.homedir(), file), path.join(work, file)),
      run: (command, input) => {
        const r = spawnSync("bash", ["-c", command], {
          cwd: os.homedir(),
          stdio: [input === undefined ? "inherit" : "pipe", "inherit", "inherit"],
          input,
        });
        if (r.status !== 0) fail(command);
      },
    };
  }
  const linked = linkedMachine(host);
  if (linked) {
    const m = overJagnar(linked, work, fail);
    return { ...m, run: (command, input) => m.run(input ?? command) };
  }
  const ssh = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=15", ...(key ? ["-i", key] : [])];
  const run = (cmd, args, input) => {
    const r = spawnSync(cmd, args, {
      cwd: work,
      stdio: [input === undefined ? "inherit" : "pipe", "inherit", "inherit"],
      input,
    });
    if (r.status !== 0) fail(`${cmd} ${args.at(-1)}`);
  };
  return {
    put: (file, to = path.basename(file)) => run("scp", [...ssh, file, `${host}:${to}`]),
    get: (file) => run("scp", [...ssh, `${host}:${file}`, file]),
    run: (command, input) => run("ssh", [...ssh, host, command], input),
  };
}

/** This tree as it is now (version included), packed as `<work>/source.tar.gz` for a build machine. */
function sourceTarball(work) {
  fs.mkdirSync(work, { recursive: true });
  // Paths relative to the folder they are in: tar and scp read "E:\..." as a host called E.
  const files = execSync("git ls-files -co --exclude-standard", { cwd: root, encoding: "utf8" })
    .split(/\r?\n/)
    .filter((p) => p && fs.existsSync(path.join(root, p)));
  fs.writeFileSync(path.join(work, "files.txt"), files.join("\n") + "\n");
  const rel = path.relative(root, work).split(path.sep).join("/");
  // COPYFILE_DISABLE: a Mac's tar would add "._" files of extended attributes to the tree.
  execSync(`tar -czf ${rel}/source.tar.gz -T ${rel}/files.txt`, {
    cwd: root,
    stdio: "inherit",
    env: { ...process.env, COPYFILE_DISABLE: "1" },
  });
}

/**
 * Builds the Windows installer and master on `host` (a Windows machine with OpenSSH) from this tree and answers both
 * brought back here, not yet signed: the update key never leaves this computer.
 */
function windowsApp(host, version, name) {
  const work = path.join(root, "src-tauri/target/windows-app");
  sourceTarball(work);
  const dir = process.env.JAGNAR_WINDOWS_APP_DIR || "jagnar-release";
  // PowerShell on the build machine: the tree unpacked over the last one (node_modules and target kept), packages
  // again only when package-lock.json changed, then the installer (its master is built with it).
  const script = [
    "$ErrorActionPreference = 'Stop'",
    `$d = Join-Path $HOME '${dir}'`,
    "New-Item -ItemType Directory -Force $d | Out-Null",
    'tar -xzf "$HOME\\jagnar-release-source.tar.gz" -C $d',
    "if ($LASTEXITCODE) { exit 1 }",
    "Set-Location $d",
    "$lock = (Get-FileHash package-lock.json).Hash",
    "if (!(Test-Path node_modules) -or ((Get-Content .lock-hash -ErrorAction SilentlyContinue) -ne $lock)) {",
    "  npm ci; if ($LASTEXITCODE) { exit 1 }; Set-Content .lock-hash $lock",
    "}",
    `$env:CARGO_BUILD_JOBS = '${process.env.JAGNAR_WINDOWS_JOBS || 4}'`, // JAGNAR_WINDOWS_JOBS: fewer when that PC is short of memory
    "npx tauri build --bundles nsis",
    "if ($LASTEXITCODE) { exit 1 }",
    `Copy-Item "src-tauri\\target\\release\\bundle\\nsis\\${name}" "$HOME\\${name}" -Force`,
    'Copy-Item "src-tauri\\target\\release\\jagnar-master.exe" "$HOME\\jagnar-master-windows.exe" -Force',
    `if (-not ((& "$HOME\\jagnar-master-windows.exe" version) -match '${version.replaceAll(".", "\\.")}')) { exit 1 }`,
  ].join("\r\n");
  fs.writeFileSync(path.join(work, "jagnar-build.ps1"), script + "\r\n");
  const m = machine(host, process.env.JAGNAR_WINDOWS_APP_KEY, work, "Windows app");
  m.put("source.tar.gz", "jagnar-release-source.tar.gz");
  m.put("jagnar-build.ps1");
  m.run("powershell -NoProfile -ExecutionPolicy Bypass -File jagnar-build.ps1");
  m.get(name);
  m.get("jagnar-master-windows.exe");
  return { installer: path.join(work, name), master: path.join(work, "jagnar-master-windows.exe") };
}

/**
 * Builds the Linux app on `host` from this tree (its files as they are now, version included) and answers the
 * tarball brought back here (jagnar, jagnar-master and the icon), not yet signed.
 */
function linuxApp(host, version, name) {
  const dir = process.env.JAGNAR_LINUX_APP_DIR || "jagnar-release";
  const work = path.join(root, "src-tauri/target/linux-app");
  sourceTarball(work);
  const m = machine(host, process.env.JAGNAR_LINUX_APP_KEY, work, "Linux app");
  m.put("source.tar.gz", "jagnar-release-source.tar.gz");
  // On the build machine: the tree unpacked over the last one (its node_modules and target kept, so it builds only
  // what changed), packages installed again only when package-lock.json changed, then the app and its master.
  const script = [
    "set -e",
    '[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"',
    'export PATH="$HOME/.local/node/bin:$HOME/.cargo/bin:$PATH"',
    `d="$HOME/${dir}"`,
    'mkdir -p "$d" && tar -xzf "$HOME/jagnar-release-source.tar.gz" -C "$d" && cd "$d"',
    'lock="$(sha256sum package-lock.json)"',
    'if [ ! -d node_modules ] || [ "$(cat .lock-hash 2>/dev/null)" != "$lock" ]; then npm ci; echo "$lock" > .lock-hash; fi',
    "CARGO_BUILD_JOBS=4 npx tauri build --no-bundle",
    "mkdir -p out && cp src-tauri/target/release/jagnar src-tauri/target/release/jagnar-master out/",
    "cp src-tauri/icons/128x128.png out/jagnar.png",
    `tar -czf "$HOME/${name}" -C out jagnar jagnar-master jagnar.png`,
    `out/jagnar-master version | grep -q "${version}"`,
  ].join("\n");
  m.run("bash -s", script + "\n");
  m.get(name);
  return path.join(work, name);
}

/**
 * MU2: builds the Mac app on `host` ("local": this Mac) from this tree and answers the tarball brought back here
 * (Jagnar.app), not yet signed with the update key, and the master on its own beside it ({ app, master }). JAGNAR_MAC_APP_KEY: its ssh key; JAGNAR_MAC_APP_DIR: the build folder there (else
 * ~/jagnar-release; a clean copy of the tree, also on this Mac, so a release never builds from a working tree's
 * leftovers).
 */
function macApp(host, version, name) {
  const dir = process.env.JAGNAR_MAC_APP_DIR || "jagnar-release";
  const work = path.join(root, "src-tauri/target/mac-app");
  sourceTarball(work);
  const m = machine(host, process.env.JAGNAR_MAC_APP_KEY, work, "Mac app");
  // ms1: the publisher's own code-signing identity (JAGNAR_MAC_SIGNING, else the publisher folder): the same
  // certificate on every build, so macOS keeps "Always Allow" (Keychain) and privacy answers across updates; ad-hoc
  // signatures change with every build and were asked again each time. Taken to the build for the build only.
  const signing = process.env.JAGNAR_MAC_SIGNING || publisherDir();
  const p12 = path.join(signing, "mac-signing.p12");
  const pass = path.join(signing, "mac-signing.pass");
  const crt = path.join(signing, "mac-signing.crt");
  if (![p12, pass, crt].every((f) => fs.existsSync(f))) {
    console.error(`The Mac signing identity is missing (mac-signing.p12, .pass, .crt in ${signing}).`);
    process.exit(1);
  }
  const identity = new crypto.X509Certificate(fs.readFileSync(crt)).fingerprint.replaceAll(":", "");
  fs.copyFileSync(p12, path.join(work, "mac-signing.p12"));
  fs.copyFileSync(pass, path.join(work, "mac-signing.pass"));
  m.run('rm -rf "$HOME/jagnar-signing" && mkdir -m 700 "$HOME/jagnar-signing"');
  try {
    m.put("mac-signing.p12", "jagnar-signing/mac-signing.p12");
    m.put("mac-signing.pass", "jagnar-signing/mac-signing.pass");
  } finally {
    fs.rmSync(path.join(work, "mac-signing.p12"), { force: true });
    fs.rmSync(path.join(work, "mac-signing.pass"), { force: true });
  }
  m.put("source.tar.gz", "jagnar-release-source.tar.gz");
  // On the Mac: the tree unpacked over the last one (node_modules and target kept), packages again only when
  // package-lock.json changed, then Jagnar.app (the master goes into its helper app by bundle.macOS.files).
  const master = "Contents/Helpers/Jagnar Master.app/Contents/MacOS/jagnar-master";
  const script = [
    "set -e",
    // The identity lives in a keychain of its own made for this build, and is gone when the build ends (failed too).
    's="$HOME/jagnar-signing"; kc="$s/build.keychain-db"',
    'trap \'security delete-keychain "$kc" 2>/dev/null; rm -rf "$s"\' EXIT',
    'pw="$(cat "$s/mac-signing.pass")"',
    'security create-keychain -p "$pw" "$kc"',
    'security set-keychain-settings "$kc"',
    'security unlock-keychain -p "$pw" "$kc"',
    'security import "$s/mac-signing.p12" -k "$kc" -P "$pw" -T /usr/bin/codesign >/dev/null',
    'security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$pw" "$kc" >/dev/null',
    'export PATH="$HOME/.local/node/bin:$HOME/.cargo/bin:$PATH"',
    `d="$HOME/${dir}"`,
    'mkdir -p "$d" && tar -xzf "$HOME/jagnar-release-source.tar.gz" -C "$d" && cd "$d"',
    'lock="$(shasum -a 256 package-lock.json)"',
    'if [ ! -d node_modules ] || [ "$(cat .lock-hash 2>/dev/null)" != "$lock" ]; then npm ci; echo "$lock" > .lock-hash; fi',
    "CI=true CARGO_BUILD_JOBS=6 npx tauri build --bundles app",
    "b=src-tauri/target/release/bundle/macos",
    // ST5 Mac: the build leaves only the linker's signature on the programs, so the bundle is not sealed and a
    // downloaded copy is refused as damaged (no "Open Anyway"). Sign the whole bundle, helper app included, with the
    // publisher's identity (ms1), and refuse to pack it unless the seal checks and names that certificate.
    `codesign --force --deep --timestamp=none --keychain "$kc" -s ${identity} "$b/Jagnar.app"`,
    'codesign --verify --deep --strict "$b/Jagnar.app"',
    // A self-signed certificate is its own root: the requirement reads certificate root = H"<its sha1>".
    `codesign -d -r- "$b/Jagnar.app" 2>&1 | grep -qi 'certificate root = H"${identity}"'`,
    `codesign -d -r- "$b/Jagnar.app/Contents/Helpers/Jagnar Master.app" 2>&1 | grep -qi 'certificate root = H"${identity}"'`,
    `COPYFILE_DISABLE=1 tar -czf "$HOME/${name}" -C "$b" Jagnar.app`,
    `"$b/Jagnar.app/${master}" version | grep -q "${version}"`,
    // The master on its own: a copy of the bundle's program, signed again by itself (the bundle's seal does not
    // travel with one file) with the same identity, and checked like the bundle.
    `cp "$b/Jagnar.app/${master}" "$HOME/jagnar-master-macos"`,
    `codesign --force --timestamp=none --keychain "$kc" -s ${identity} -i dev.jagnar.master "$HOME/jagnar-master-macos"`,
    'codesign --verify --strict "$HOME/jagnar-master-macos"',
    `codesign -d -r- "$HOME/jagnar-master-macos" 2>&1 | grep -qi 'certificate root = H"${identity}"'`,
    `"$HOME/jagnar-master-macos" version | grep -q "${version}"`,
  ].join("\n");
  m.run("bash -s", script + "\n");
  m.get(name);
  m.get("jagnar-master-macos");
  return { app: path.join(work, name), master: path.join(work, "jagnar-master-macos") };
}

/** Signs a file with the update key (Tauri's signer writes <file>.sig beside it) and answers the signature. */
function signFile(file) {
  execSync(`npx tauri signer sign -f "${keyFile}" -p "${process.env.JAGNAR_UPDATER_KEY_PASSWORD ?? ""}" "${file}"`, {
    cwd: root,
    stdio: "ignore",
  });
  return fs.readFileSync(`${file}.sig`, "utf8").trim();
}

/** What is out of date before a release: Claude Code itself, and models it knows that Jagnar does not offer yet. */
async function releaseCheck(root) {
  const problems = [];
  let installed = "";
  try {
    installed = (execSync("claude --version", { encoding: "utf8" }).match(/\d+\.\d+\.\d+/) ?? [""])[0];
  } catch {
    problems.push("Claude Code is not installed on this computer, so its version and models cannot be checked.");
    return problems;
  }
  try {
    const res = await fetch("https://registry.npmjs.org/@anthropic-ai/claude-code/latest");
    const latest = (await res.json()).version;
    const n = (v) => v.split(".").map(Number);
    const [a, b] = [n(latest), n(installed)];
    if (a[0] > b[0] || (a[0] === b[0] && (a[1] > b[1] || (a[1] === b[1] && a[2] > b[2]))))
      problems.push(`Claude Code ${latest} is out (here ${installed}): run "claude update", then publish again.`);
  } catch {
    console.warn("(The newest Claude Code version could not be looked up; going on.)");
  }
  // The models the installed Claude Code knows, by family, against Jagnar's built-in fallback table. The window
  // reads the current models from Claude Code itself, so this only keeps the fallback (no Claude Code answer) and the
  // prices of new models current.
  try {
    const exe = execSync(process.platform === "win32" ? "where claude" : "command -v claude", { encoding: "utf8" })
      .split(/\r?\n/)[0]
      .trim();
    const text = fs.readFileSync(fs.realpathSync(exe)).toString("latin1");
    const known = new Set(text.match(/claude-(fable|opus|sonnet|haiku)-\d+(?:-\d+)?(?![\w.-])/g) ?? []);
    const tables = ["src/lib/agents/claudeModels.ts", "src-tauri/src/claude_models.rs"];
    const offeredIn = tables.map(
      (f) =>
        new Set(
          // Test data after the Rust file's tests marker is not the table.
          fs
            .readFileSync(path.join(root, f), "utf8")
            .split("#[cfg(test)]")[0]
            .match(/claude-(fable|opus|sonnet|haiku)-\d+(?:-\d+)?/g) ?? [],
        ),
    );
    const ver = (id) => id.split("-").slice(2).map(Number);
    const newer = (x, y) => {
      const [a, b] = [ver(x), ver(y)];
      for (let i = 0; i < Math.max(a.length, b.length); i++)
        if ((a[i] ?? 0) !== (b[i] ?? 0)) return (a[i] ?? 0) > (b[i] ?? 0);
      return false;
    };
    for (const family of ["fable", "opus", "sonnet", "haiku"]) {
      const best = (set) =>
        [...set].filter((m) => m.startsWith(`claude-${family}-`)).reduce((t, m) => (!t || newer(m, t) ? m : t), "");
      const k = best(known);
      offeredIn.forEach((offered, i) => {
        const o = best(offered);
        if (k && (!o || newer(k, o)))
          problems.push(
            `Claude Code knows ${k}, but the built-in table in ${tables[i]} has ${o || "no " + family + " model"}: add its row (id, name, price) there and in the knowledge release's claude-models.json.`,
          );
      });
    }
  } catch {
    console.warn("(Claude Code's models could not be read; going on.)");
  }
  return problems;
}

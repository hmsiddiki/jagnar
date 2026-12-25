// A build machine reached through Jagnar itself (`jagnar-master on <machine> run`), for scripts/publish-update.mjs:
// for a linked machine that is on another network, where ssh does not reach. Files go as base64 pieces and are checked
// by SHA-256 on both sides; a build runs there by itself while this side asks how it goes, so a link that drops for a
// moment does not stop it.
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/** Bytes of a file in one piece. */
export const PIECE = 1_200_000;
const TRIES = 5;

/** "jagnar:<machine>" names a linked machine; anything else (user@host, "local") answers "". */
export function linkedMachine(host) {
  return host.startsWith("jagnar:") ? host.slice("jagnar:".length).trim() : "";
}

export function pieces(data, size = PIECE) {
  const out = [];
  for (let at = 0; at < data.length; at += size) out.push(data.subarray(at, at + size));
  return out;
}

const sha = (data) => crypto.createHash("sha256").update(data).digest("hex");
/** A name put into the machine's shell: only plain file names are used here. */
function plain(name) {
  if (!/^[\w.-]+(\/[\w.-]+)*$/.test(name) || name.includes("..")) throw new Error(`Not a plain file name: ${name}`);
  return name;
}
const wait = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

/** Runs a script on the machine through this computer's Jagnar: { ok, out, err }. */
function throughJagnar(name) {
  const master = process.env.JAGNAR_ON_MASTER || "jagnar-master";
  const data =
    process.env.JAGNAR_ON_DATA || path.join(os.homedir(), "Library", "Application Support", "dev.jagnar.desktop");
  return (script) => {
    const r = spawnSync(master, ["--data", data, "on", "--timeout", "90", name, "run", "-"], {
      input: script,
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
      timeout: 120_000,
    });
    return { ok: r.status === 0, out: r.stdout ?? "", err: r.stderr || String(r.error ?? "") };
  };
}

/** The same put, get and run as publish-update.mjs's ssh machine. `call` and `pause` are given by the tests. */
export function overJagnar(name, work, fail, call = throughJagnar(name), pause = wait) {
  // Only for scripts that may run twice.
  const ask = (script, what) => {
    let last;
    for (let i = 0; i < TRIES; i++) {
      last = call(script);
      if (last.ok) return last.out;
      pause(3000 * (i + 1));
    }
    return fail(`${what}: ${last.err.trim() || last.out.trim()}`);
  };
  return {
    put(file, to = path.basename(file)) {
      const data = fs.readFileSync(path.join(work, file));
      const at = `$HOME/${plain(to)}`;
      const parts = pieces(data);
      ask(`rm -rf "${at}.parts" && mkdir -p "${at}.parts"\n`, `put ${to}`);
      parts.forEach((p, i) => {
        const n = String(i).padStart(5, "0");
        ask(`base64 -d > "${at}.parts/${n}" <<'PIECE'\n${p.toString("base64")}\nPIECE\n`, `put ${to}, piece ${i + 1}`);
      });
      const check = `cat "${at}.parts"/* > "${at}" && sha256sum "${at}" | cut -d' ' -f1\n`;
      const got = ask(check, `put ${to}`);
      if (got.trim() !== sha(data)) return fail(`put ${to}: it arrived different`);
      ask(`rm -rf "${at}.parts"\n`, `put ${to}`);
    },
    get(file) {
      const at = `$HOME/${plain(file)}`;
      const [size, sum] = ask(`stat -c %s "${at}" && sha256sum "${at}" | cut -d' ' -f1\n`, `get ${file}`)
        .trim()
        .split(/\s+/);
      const parts = [];
      for (let i = 0; i * PIECE < Number(size); i++) {
        const cut = `tail -c +${i * PIECE + 1} "${at}" | head -c ${PIECE} | base64 -w0\n`;
        parts.push(Buffer.from(ask(cut, `get ${file}, piece ${i + 1}`), "base64"));
      }
      const data = Buffer.concat(parts);
      if (sha(data) !== sum) return fail(`get ${file}: it arrived different`);
      fs.writeFileSync(path.join(work, file), data);
    },
    /** `script` (bash) runs by itself on the machine; its last lines are shown as it goes. */
    run(script, every = 15_000) {
      const dir = `$HOME/.jagnar-build-${crypto.randomBytes(4).toString("hex")}`;
      const b64 = Buffer.from(script).toString("base64");
      // mkdir is the lock: asked twice (the first answer lost), it still starts once.
      ask(
        `d="${dir}"; if mkdir "$d" 2>/dev/null; then echo ${b64} | base64 -d > "$d/build.sh"; ` +
          // The machine stays awake while it builds, where it can be asked to.
          `k="systemd-inhibit --what=sleep:idle --who=Jagnar --why=Build"; $k true 2>/dev/null || k=""; ` +
          `nohup setsid $k bash -c 'bash "$1/build.sh" > "$1/log" 2>&1; echo $? > "$1/code.new"; mv "$1/code.new" "$1/code"' ` +
          `_ "$d" > /dev/null 2>&1 < /dev/null & fi; true\n`,
        "start the build",
      );
      let shown = "";
      for (;;) {
        pause(every);
        const out = ask(`d="${dir}"; tail -n 1 "$d/log" | cut -c1-200; echo; cat "$d/code" 2>/dev/null; true\n`, "ask");
        const lines = out.trimEnd().split("\n");
        const code = /^\d+$/.test(lines.at(-1)) && lines.length > 1 ? Number(lines.at(-1)) : null;
        if (lines[0] !== shown) console.log(`[${name}] ${(shown = lines[0])}`);
        if (code === null) continue;
        if (code !== 0) console.error(ask(`tail -n 40 "${dir}/log"\n`, "read the log"));
        ask(`rm -rf "${dir}"\n`, "clean up");
        if (code !== 0) return fail(`the build ended with ${code}`);
        return;
      }
    },
  };
}

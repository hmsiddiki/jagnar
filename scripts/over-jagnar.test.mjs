// @vitest-environment node
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { linkedMachine, overJagnar, PIECE, pieces } from "./over-jagnar.mjs";

// The "machine" is a bash here with a home folder of its own. A Mac has no sha256sum, stat -c or setsid: small stand-ins.
let home, work, calls, drop;
const fail = (why) => {
  throw new Error(why);
};
const call = (script) => {
  calls++;
  if (drop > 0 && drop--) return { ok: false, out: "", err: "not connected" };
  const r = spawnSync("bash", ["-s"], {
    input: script,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    env: { HOME: home, PATH: `${home}/bin:${process.env.PATH}` },
  });
  return { ok: r.status === 0, out: r.stdout, err: r.stderr };
};
const pause = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, Math.min(ms, 50));
const machine = () => overJagnar("m", work, fail, call, pause);

beforeEach(() => {
  home = fs.mkdtempSync(path.join(os.tmpdir(), "oj-home-"));
  work = fs.mkdtempSync(path.join(os.tmpdir(), "oj-work-"));
  calls = drop = 0;
  if (process.platform === "darwin") {
    fs.mkdirSync(`${home}/bin`);
    const tool = (n, body) => fs.writeFileSync(`${home}/bin/${n}`, `#!/bin/bash\n${body}\n`, { mode: 0o755 });
    tool("sha256sum", 'exec shasum -a 256 "$@"');
    tool("stat", 'exec /usr/bin/stat -f %z "$3"');
    tool("setsid", 'exec "$@"');
    tool("base64", 'if [ "$1" = -w0 ]; then /usr/bin/base64 | tr -d "\\n"; else exec /usr/bin/base64 "$@"; fi');
  }
});
afterEach(() => [home, work].forEach((d) => fs.rmSync(d, { recursive: true, force: true })));

describe.skipIf(process.platform === "win32")("a build machine through Jagnar", () => {
  it("is named jagnar:<machine>", () => {
    expect(linkedMachine("jagnar:neel-X390")).toBe("neel-X390");
    expect(linkedMachine("me@host")).toBe("");
    expect(pieces(Buffer.alloc(5), 2).map((p) => p.length)).toEqual([2, 2, 1]);
  });

  it("takes a file there and back whole, over a link that drops", () => {
    const data = crypto.randomBytes(PIECE * 2 + 7);
    fs.writeFileSync(path.join(work, "a.bin"), data);
    drop = 2;
    machine().put("a.bin", "b.bin");
    expect(fs.readFileSync(path.join(home, "b.bin")).equals(data)).toBe(true);
    expect(fs.existsSync(path.join(home, "b.bin.parts"))).toBe(false);
    drop = 1;
    machine().get("b.bin");
    expect(fs.readFileSync(path.join(work, "b.bin")).equals(data)).toBe(true);
    expect(() => machine().get("../x")).toThrow("plain file name");
  });

  it("runs a build to its end and says when it failed", () => {
    machine().run('sleep 0.3; echo built > "$HOME/done"', 50);
    expect(fs.readFileSync(path.join(home, "done"), "utf8")).toBe("built\n");
    expect(() => machine().run("echo broken; exit 3", 50)).toThrow("ended with 3");
    expect(fs.readdirSync(home).filter((f) => f.startsWith(".jagnar-build"))).toEqual([]);
  });

  it("gives up when the machine stays away", () => {
    drop = 100;
    expect(() => machine().run("true", 50)).toThrow("not connected");
    expect(calls).toBe(5);
  });
});

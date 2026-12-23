// The phone app on the Play Store (PLAN-MOBILE step 12).
//
//   node scripts/play-store.mjs bundle [--build-number N]      signed app bundle, checked against the upload key
//   node scripts/play-store.mjs upload [--track internal] [--draft] [--notes "text"]
//
// Google keeps the app signing key (Play App Signing); we sign with the upload key, which lives in the private
// publisher folder: play-upload.jks with its password in play-upload.pass (or the files named by
// JAGNAR_UPLOAD_KEYSTORE and JAGNAR_UPLOAD_KEY_PASS_FILE). The upload uses a Play Console service account's key,
// play-service-account.json (or JAGNAR_PLAY_SERVICE_ACCOUNT). None of these ever go into the repository.
// An upload is a publish: the owner is asked first. On an app never released yet, the first release must be a
// draft (--draft); the owner then sends it out in the Play Console. The app is past that since build 8: upload without --draft.
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { publisherFile } from "./publisher.mjs";

export const PACKAGE = "dev.jagnar.mobile";
const mobile = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "mobile");
export const BUNDLE = path.join(mobile, "build", "app", "outputs", "bundle", "release", "app-release.aab");
const API = "https://androidpublisher.googleapis.com";
const SCOPE = "https://www.googleapis.com/auth/androidpublisher";

/** The signed request a service account trades for an access token (RS256, one hour). */
export function serviceJwt(account, nowSeconds) {
  if (!account?.client_email || !account?.private_key)
    throw new Error("the service-account key has no client_email or private_key");
  const part = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
  const head = part({ alg: "RS256", typ: "JWT" });
  const claims = part({
    iss: account.client_email,
    scope: SCOPE,
    aud: account.token_uri || "https://oauth2.googleapis.com/token",
    iat: nowSeconds,
    exp: nowSeconds + 3600,
  });
  const signature = crypto.createSign("RSA-SHA256").update(`${head}.${claims}`).sign(account.private_key, "base64url");
  return `${head}.${claims}.${signature}`;
}

/** The track's new release, as the Play API takes it. */
export function trackRelease(track, versionCode, { draft = false, notes = "" } = {}) {
  const release = { versionCodes: [String(versionCode)], status: draft ? "draft" : "completed" };
  if (notes) release.releaseNotes = [{ language: "en-US", text: notes }];
  return { track, releases: [release] };
}

/** The SHA-256 fingerprint in keytool's text ("SHA256: AB:CD:…"), or null. */
export function sha256Of(keytoolText) {
  return keytoolText.match(/SHA256:\s*([0-9A-F:]{95})/i)?.[1]?.toUpperCase() ?? null;
}

function option(args, name, fallback) {
  const at = args.indexOf(name);
  return at >= 0 ? args[at + 1] : fallback;
}

function uploadKey() {
  const store = publisherFile("JAGNAR_UPLOAD_KEYSTORE", "play-upload.jks");
  const passFile = publisherFile("JAGNAR_UPLOAD_KEY_PASS_FILE", "play-upload.pass");
  if (!fs.existsSync(store) || !fs.existsSync(passFile))
    throw new Error(`no upload key: ${store} and ${passFile} are needed`);
  return { store, pass: fs.readFileSync(passFile, "utf8").trim() };
}

function keytool(args) {
  const out = spawnSync("keytool", args, { encoding: "utf8" });
  if (out.status !== 0) throw new Error(`keytool failed: ${out.stderr || out.stdout}`);
  return out.stdout;
}

/**
 * The version in pubspec.yaml and the phone core's (mobile/rust/Cargo.toml), which the phone reports to jagnar.com:
 * an error when they differ (build 10 went up reporting the version before, 2026-12-24).
 */
export function versionMismatch(pubspec, cargo) {
  const app = /^version:\s*([^+\s]+)/m.exec(pubspec)?.[1];
  const core = /^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1];
  if (!app || !core) return "the version was not found in pubspec.yaml or mobile/rust/Cargo.toml";
  return app === core ? null : `pubspec.yaml says ${app} but mobile/rust/Cargo.toml says ${core}: set both`;
}

function bundle(args) {
  const mismatch = versionMismatch(
    fs.readFileSync(path.join(mobile, "pubspec.yaml"), "utf8"),
    fs.readFileSync(path.join(mobile, "rust", "Cargo.toml"), "utf8"),
  );
  if (mismatch) throw new Error(mismatch);
  const key = uploadKey();
  const flutterArgs = ["build", "appbundle", "--release"];
  const number = option(args, "--build-number");
  if (number) flutterArgs.push("--build-number", number);
  const env = { ...process.env, JAGNAR_UPLOAD_KEYSTORE: key.store, JAGNAR_UPLOAD_KEY_PASS: key.pass };
  const fcm = path.join(path.dirname(fileURLToPath(import.meta.url)), "flutter-fcm.mjs");
  const built = spawnSync(process.execPath, [fcm, ...flutterArgs], { stdio: "inherit", env, shell: false });
  if (built.status !== 0) return built.status ?? 1;
  // The bundle must carry the upload key's certificate, never the debug key's (the store refuses that).
  const want = sha256Of(keytool(["-list", "-v", "-keystore", key.store, "-storepass", key.pass, "-alias", "upload"]));
  const got = sha256Of(keytool(["-printcert", "-jarfile", BUNDLE]));
  if (!want || want !== got) {
    console.error(`The bundle is not signed with the upload key (bundle ${got}, key ${want}).`);
    return 1;
  }
  console.log(`Signed with the upload key: ${BUNDLE} (${(fs.statSync(BUNDLE).size / 1048576).toFixed(1)} MB)`);
  return 0;
}

async function call(token, method, url, body, type = "application/json") {
  const response = await fetch(url, {
    method,
    headers: { authorization: `Bearer ${token}`, "content-type": type },
    body: body === undefined ? undefined : type === "application/json" ? JSON.stringify(body) : body,
  });
  const text = await response.text();
  if (!response.ok) throw new Error(`${method} ${url.replace(API, "")}: ${response.status} ${text}`);
  return text ? JSON.parse(text) : {};
}

async function upload(args) {
  const file = publisherFile("JAGNAR_PLAY_SERVICE_ACCOUNT", "play-service-account.json");
  if (!fs.existsSync(file)) throw new Error(`no Play Console service-account key at ${file}`);
  if (!fs.existsSync(BUNDLE)) throw new Error(`no bundle at ${BUNDLE}: run "bundle" first`);
  const account = JSON.parse(fs.readFileSync(file, "utf8"));
  const tokenResponse = await fetch(account.token_uri || "https://oauth2.googleapis.com/token", {
    method: "POST",
    headers: { "content-type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({
      grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
      assertion: serviceJwt(account, Math.floor(Date.now() / 1000)),
    }),
  });
  const tokenJson = await tokenResponse.json();
  if (!tokenResponse.ok) throw new Error(`no access token: ${JSON.stringify(tokenJson)}`);
  const token = tokenJson.access_token;
  const app = `${API}/androidpublisher/v3/applications/${PACKAGE}`;
  const edit = await call(token, "POST", `${app}/edits`, {});
  const uploaded = await call(
    token,
    "POST",
    `${API}/upload/androidpublisher/v3/applications/${PACKAGE}/edits/${edit.id}/bundles?uploadType=media`,
    fs.readFileSync(BUNDLE),
    "application/octet-stream",
  );
  const track = option(args, "--track", "internal");
  const release = trackRelease(track, uploaded.versionCode, {
    draft: args.includes("--draft"),
    notes: option(args, "--notes", ""),
  });
  await call(token, "PUT", `${app}/edits/${edit.id}/tracks/${track}`, release);
  await call(token, "POST", `${app}/edits/${edit.id}:commit`);
  console.log(`Version ${uploaded.versionCode} is on the ${track} track (${release.releases[0].status}).`);
  return 0;
}

async function main(args) {
  if (args[0] === "bundle") return bundle(args.slice(1));
  if (args[0] === "upload") return upload(args.slice(1));
  console.error(
    "Usage: node scripts/play-store.mjs bundle [--build-number N] | upload [--track internal] [--draft] [--notes text]",
  );
  return 2;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then(
    (code) => process.exit(code),
    (error) => {
      console.error(error.message);
      process.exit(1);
    },
  );
}

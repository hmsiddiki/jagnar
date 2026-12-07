// Runs flutter in mobile/ with the Android app's Firebase settings, so the build can receive pushes.
//
//   node scripts/flutter-fcm.mjs build apk --release
//   node scripts/flutter-fcm.mjs run -d emulator-5554
//
// The settings come from firebase-google-services.json in the private publisher folder (or the file named by
// JAGNAR_FIREBASE_APP). That file never goes into the repository; only its four public app values are handed to the
// build as --dart-define (lib/src/push.dart reads them). Without the file the build still works, with pushes off.
// Flutter is looked for on PATH, then in ~/development/flutter/bin.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { onWindows, publisherFile } from "./publisher.mjs";

/** The four values the app needs, read from a google-services.json text. Throws on a file that lacks one. */
export function fcmDefines(text) {
  const json = JSON.parse(text);
  const client = json.client?.[0];
  const values = {
    FCM_API_KEY: client?.api_key?.[0]?.current_key,
    FCM_APP_ID: client?.client_info?.mobilesdk_app_id,
    FCM_SENDER_ID: json.project_info?.project_number,
    FCM_PROJECT_ID: json.project_info?.project_id,
  };
  for (const [name, value] of Object.entries(values))
    if (typeof value !== "string" || !value) throw new Error(`the Firebase app file has no value for ${name}`);
  return Object.entries(values).map(([name, value]) => `--dart-define=${name}=${value}`);
}

function flutter() {
  const name = onWindows ? "flutter.bat" : "flutter";
  const found = spawnSync(onWindows ? "where" : "which", [name], { encoding: "utf8" });
  if (found.status === 0) return name;
  const home = path.join(os.homedir(), "development", "flutter", "bin", name);
  if (fs.existsSync(home)) return home;
  throw new Error("flutter was not found on PATH or in ~/development/flutter/bin");
}

function main(args) {
  if (args.length === 0) {
    console.error("Usage: node scripts/flutter-fcm.mjs <flutter command and options>");
    return 2;
  }
  const file = publisherFile("JAGNAR_FIREBASE_APP", "firebase-google-services.json");
  let defines = [];
  if (fs.existsSync(file)) {
    defines = fcmDefines(fs.readFileSync(file, "utf8"));
    console.log(`Firebase settings from ${file}`);
  } else {
    console.warn(`No ${file}: this build gets no pushes.`);
  }
  // The defines belong to commands that build; flutter refuses them on others (test, analyze, pub).
  const builds = ["build", "run", "drive"].includes(args[0]);
  const all = builds ? [...args, ...defines] : args;
  const mobile = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "mobile");
  const result = spawnSync(flutter(), all, { cwd: mobile, stdio: "inherit", shell: onWindows });
  return result.status ?? 1;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exit(main(process.argv.slice(2)));
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
}

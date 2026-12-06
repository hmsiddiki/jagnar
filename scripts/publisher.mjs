// Where the publishing scripts keep their private keys and put the update channel together, on the computer they run
// on. Windows keeps the places it always had; a Mac (the dev machine since 2026-12-06) or Linux has its own.
//
//   JAGNAR_PUBLISHER_DIR   the private publisher folder (updater.key, knowledge.key, mac-signing.p12/.pass/.crt)
//   JAGNAR_UPDATES_DIR     the channel folder a publish writes (scripts/sync-channel-to-site.mjs puts it online)
//   JAGNAR_UPDATES_URL     the channel's address written into latest.json (the sync turns it into the site's)
import os from "node:os";
import path from "node:path";

export const onWindows = process.platform === "win32";

/** The private publisher folder: never in the repository, never sent anywhere but the build that needs it. */
export function publisherDir() {
  if (process.env.JAGNAR_PUBLISHER_DIR) return process.env.JAGNAR_PUBLISHER_DIR;
  if (onWindows) return path.join(process.env.APPDATA ?? "", "Jagnar-publisher");
  if (process.platform === "darwin")
    return path.join(os.homedir(), "Library", "Application Support", "Jagnar-publisher");
  return path.join(os.homedir(), ".config", "jagnar-publisher");
}

/** A file in the publisher folder, or the file named by its own variable. */
export function publisherFile(envName, file) {
  return process.env[envName] || path.join(publisherDir(), file);
}

/** The channel folder: where a publish puts the builds, their signatures and latest.json together. */
export function channelDir() {
  if (process.env.JAGNAR_UPDATES_DIR) return process.env.JAGNAR_UPDATES_DIR;
  if (onWindows) return "E:/Wnmp/nginx-bins/default/www/jagnar-updates/dev";
  return path.join(os.homedir(), "jagnar-channel", "dev");
}

/** The channel's address in latest.json as written; sync-channel-to-site.mjs moves the builds to the download site. */
export const channelUrl = process.env.JAGNAR_UPDATES_URL || "https://qlopy.top/jagnar-updates/dev";

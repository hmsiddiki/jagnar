/** Return points (owner, 2026-12-02): before every run Jagnar keeps the project's files and database as they were;
 * after the run, "Rewind to before this run" puts both back in one action. These are the words the plan screen uses. */

export interface ReturnPointInfo {
  /** Seconds since 1970. */
  at: number;
  /** The file snapshot is still there. */
  files: boolean;
  /** The database's name, when it was saved too. */
  db: string;
  /** Why the database was not saved, when it could not be. */
  dbNote: string;
  rewoundAt: number | null;
}

export interface Rewound {
  /** Files changed after the run ended: nothing was done yet. */
  asked: string[];
  done: boolean;
  restored: string[];
  removed: string[];
  kept: string[];
  movedTo: string;
  db: string;
  said: string;
}

function time(secs: number): string {
  const d = new Date(secs * 1000);
  const hm = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const same = new Date().toDateString() === d.toDateString();
  return same ? hm : `${d.toLocaleDateString()} ${hm}`;
}

/** One line under the run: what the return point holds. Empty when there is nothing to rewind to. */
export function pointLine(p: ReturnPointInfo | null): string {
  if (!p || !p.files) return "";
  const what = p.db ? `the files and the database ${p.db}` : "the files";
  if (p.rewoundAt) return `Rewound at ${time(p.rewoundAt)}: ${what} are as they were before this run.`;
  const note = !p.db && p.dbNote ? ` Not the database: ${p.dbNote}.` : "";
  return `Saved before this run (${time(p.at)}): ${what}.${note}`;
}

/** The one question when files changed after the run ended. */
export function rewindQuestion(asked: string[]): string {
  const n = asked.length;
  const shown = asked.slice(0, 5).join(", ") + (n > 5 ? ` and ${n - 5} more` : "");
  return `${n === 1 ? "A file was" : `${n} files were`} changed after this run (${shown}). Rewinding puts ${n === 1 ? "it" : "them"} back too. Rewind anyway?`;
}

/** Copy-first, offered before the run as one plain question (never the default). */
export function copyQuestion(size: { files: number; bytes: number } | null): string {
  const gb = size ? size.bytes / 1024 ** 3 : 0;
  const amount = size
    ? ` (${size.files.toLocaleString("en")} files, ${gb >= 1 ? `${gb.toFixed(1)} GB` : `${Math.max(1, Math.round(size.bytes / 1024 ** 2))} MB`})`
    : "";
  return `Work on a copy first? The steps change a copy of the project${amount}, and the work reaches the project only when every step is done. Without it the steps change the project itself, and you can rewind it after the run.`;
}

/** The copy's state under the run. */
export function copyLine(c: { copy: string; status: string; said: string } | null): string {
  if (!c) return "";
  if (c.status === "working") return `The steps work on a copy at ${c.copy}.`;
  return c.said;
}

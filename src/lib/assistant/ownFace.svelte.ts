/**
 * PLAN-ASSISTANT 8: which face Jagnar shows, the same in every window (the main window's sidebar and layer, the own
 * window, the floating face). The picture is kept in the app's own browser storage (IndexedDB: it is too big for the
 * settings), its profile (where the eyes and mouth are) and a change mark in localStorage; the other windows see the
 * mark change and load the new face.
 */

import { DEFAULT_PROFILE, parseProfile, type FaceProfile } from "./faceProfile";

/** Jagnar's own face. */
export const DEFAULT_FACE_URL = "/assistant/face-a.png";
const KEY = "jagnar.face";
const DB = "jagnar-face";
const STORE = "face";

function openDb(): Promise<IDBDatabase> {
  return new Promise((ok, fail) => {
    const r = indexedDB.open(DB, 1);
    r.onupgradeneeded = () => r.result.createObjectStore(STORE);
    r.onsuccess = () => ok(r.result);
    r.onerror = () => fail(r.error);
  });
}

async function withStore<T>(mode: IDBTransactionMode, run: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await openDb();
  try {
    return await new Promise<T>((ok, fail) => {
      const req = run(db.transaction(STORE, mode).objectStore(STORE));
      req.onsuccess = () => ok(req.result);
      req.onerror = () => fail(req.error);
    });
  } finally {
    db.close();
  }
}

/** The picture as a data: address (the window's rules allow those for pictures, not blob: ones). */
function dataUrl(b: Blob): Promise<string> {
  return new Promise((ok, fail) => {
    const r = new FileReader();
    r.onload = () => ok(String(r.result));
    r.onerror = () => fail(r.error);
    r.readAsDataURL(b);
  });
}

class OwnFace {
  /** The picture to draw (Jagnar's own, or the user's from storage). */
  url = $state(DEFAULT_FACE_URL);
  profile = $state<FaceProfile>(DEFAULT_PROFILE);
  /** The user's own face is in use. */
  custom = $state(false);

  constructor() {
    if (typeof window === "undefined") return;
    void this.load();
    window.addEventListener("storage", (e) => {
      if (e.key === KEY) void this.load();
    });
  }

  /** Reads the face in use (falls back to Jagnar's own when anything is missing). */
  async load(): Promise<void> {
    let mark: { profile?: unknown } | null = null;
    try {
      mark = JSON.parse(localStorage.getItem(KEY) ?? "null");
    } catch {
      mark = null;
    }
    if (!mark) return this.#show(null, DEFAULT_PROFILE);
    try {
      const blob = await withStore<Blob | undefined>("readonly", (s) => s.get("picture"));
      this.#show(blob ? await dataUrl(blob) : null, blob ? parseProfile(mark.profile) : DEFAULT_PROFILE);
    } catch {
      this.#show(null, DEFAULT_PROFILE);
    }
  }

  /** `url` null = Jagnar's own face. */
  #show(url: string | null, profile: FaceProfile): void {
    this.url = url ?? DEFAULT_FACE_URL;
    this.profile = profile;
    this.custom = !!url;
  }

  /** Uses the user's own face from now on, in every window. */
  async save(picture: Blob, profile: FaceProfile): Promise<void> {
    await withStore("readwrite", (s) => s.put(picture, "picture"));
    localStorage.setItem(KEY, JSON.stringify({ profile, at: Date.now() }));
    this.#show(await dataUrl(picture), profile);
  }

  /** Back to Jagnar's own face. */
  async reset(): Promise<void> {
    localStorage.removeItem(KEY);
    this.#show(null, DEFAULT_PROFILE);
    await withStore("readwrite", (s) => s.delete("picture")).catch(() => {});
  }
}

export const ownFace = new OwnFace();

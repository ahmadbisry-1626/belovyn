import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { get, set as idbSet } from "idb-keyval";
import { forgetIcon } from "./icons";

export type ShelfItem = {
  id: string;
  path: string;
  name: string;
  isDir: boolean;
};

type PathInfo = { path: string; exists: boolean; isDir: boolean };

type Store = {
  items: ShelfItem[];
  missing: ReadonlySet<string>; // ids whose file or folder no longer exists
  fresh: ReadonlySet<string>; // just pinned, highlighted for a moment
  dragging: boolean; // files are being dragged over the island
  loaded: boolean;
};

const KEY = "belovyn-shelf";
const MAX_ITEMS = 60;
const NONE: ReadonlySet<string> = new Set();

let state: Store = {
  items: [],
  missing: NONE,
  fresh: NONE,
  dragging: false,
  loaded: false,
};

const subs = new Set<() => void>();

function set(patch: Partial<Store>) {
  state = { ...state, ...patch };
  subs.forEach((fn) => fn());
}

// ---------- persistence ----------

let initPromise: Promise<void> | undefined;

function init() {
  initPromise ??= get<ShelfItem[]>(KEY)
    .then((saved) => set({ items: saved ?? [], loaded: true }))
    .catch(() => set({ loaded: true }));
  return initPromise;
}

let saveTimer: ReturnType<typeof setTimeout> | undefined;
let freshTimer: ReturnType<typeof setTimeout> | undefined;

function persist() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => idbSet(KEY, state.items), 400);
}

// ---------- helpers ----------

const norm = (p: string) =>
  p.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();

const baseName = (p: string) =>
  p.split(/[\\/]/).filter(Boolean).pop() ?? p;

// ---------- actions ----------

export async function addPaths(paths: string[]) {
  await init();

  const known = new Set(state.items.map((i) => norm(i.path)));
  const fresh = new Map<string, string>();
  for (const p of paths) {
    const k = norm(p);
    if (!known.has(k) && !fresh.has(k)) fresh.set(k, p);
  }
  if (!fresh.size) return;

  const infos = await invoke<PathInfo[]>("shelf_stat", {
    paths: [...fresh.values()],
  });

  const added: ShelfItem[] = infos
    .filter((i) => i.exists)
    .map((i) => ({
      id: crypto.randomUUID(),
      path: i.path,
      name: baseName(i.path),
      isDir: i.isDir,
    }));
  if (!added.length) return;

  set({
    items: [...state.items, ...added].slice(0, MAX_ITEMS),
    fresh: new Set(added.map((i) => i.id)),
  });
  clearTimeout(freshTimer);
  freshTimer = setTimeout(() => set({ fresh: NONE }), 1400);
  persist();
}

export function removeItem(id: string) {
  const item = state.items.find((i) => i.id === id);
  if (item) forgetIcon(item.path); // frees the image memory
  set({ items: state.items.filter((i) => i.id !== id) });
  persist();
}

export function setDragging(dragging: boolean) {
  if (state.dragging !== dragging) set({ dragging });
}

/** Re-checks which items still exist. Called when the Shelf opens, never on a timer. */
export async function refreshShelf() {
  await init();

  const snapshot = state.items;
  if (!snapshot.length) {
    if (state.missing.size) set({ missing: NONE });
    return;
  }

  try {
    const infos = await invoke<PathInfo[]>("shelf_stat", {
      paths: snapshot.map((i) => i.path),
    });

    const gone = new Set<string>();
    snapshot.forEach((item, i) => {
      if (!infos[i]?.exists) gone.add(item.id);
    });

    const same =
      gone.size === state.missing.size &&
      [...gone].every((id) => state.missing.has(id));
    if (!same) set({ missing: gone });
  } catch {
    /* keep the last known state */
  }
}

export function openItem(item: ShelfItem) {
  // if it fails, the file probably vanished, so re-check and mark it missing
  return invoke("shelf_open", { path: item.path }).catch(() => refreshShelf());
}

// ---------- hook ----------

function subscribe(cb: () => void) {
  subs.add(cb);
  void init();
  return () => {
    subs.delete(cb);
  };
}

/** Subscribe to a slice: the component only re-renders when that slice changes. */
export function useShelf<T>(select: (s: Store) => T): T {
  return useSyncExternalStore(subscribe, () => select(state));
}

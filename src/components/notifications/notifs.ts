import { useSyncExternalStore } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { getSettings } from "../../settings";

type Prefs = { muted: string[]; hidePreview: boolean; native: boolean };

const PREFS_KEY = "ntf.prefs";

function loadPrefs(): Prefs {
  try {
    const p = JSON.parse(localStorage.getItem(PREFS_KEY) ?? "null") as Partial<Prefs> | null;
    return { muted: p?.muted ?? [], hidePreview: !!p?.hidePreview, native: !!p?.native };
  } catch {
    return { muted: [], hidePreview: false, native: false };
  }
}

// apps already silenced this session
const silenced = new Set<string>();

export type Notif = {
  id: number;
  app: string;
  appId: string;
  title: string;
  body: string;
  time: number;
  icon?: string | null;
  own?: boolean;
};

type State = {
  items: Notif[]; // newest first
  icons: Record<string, string>; // appId to data URL
  alert: Notif | null; // drives the collapsed notch
  unread: number;
  prefs: Prefs;
};

const MAX = 30;

let state: State = { items: [], icons: {}, alert: null, unread: 0, prefs: loadPrefs() };
const subs = new Set<() => void>();
let alertTimer: ReturnType<typeof setTimeout> | undefined;

function set(patch: Partial<State>) {
  state = { ...state, ...patch };
  subs.forEach((f) => f());
}

const subscribe = (f: () => void) => {
  subs.add(f);
  return () => subs.delete(f);
};

// selectors must return primitives or stable references
export function useNotifs<T>(select: (s: State) => T): T {
  return useSyncExternalStore(subscribe, () => select(state));
}

export const markRead = () => state.unread && set({ unread: 0 });

export function startNotifs() {
  const subsReady = Promise.all([
    listen<{ items: Notif[]; silent: boolean }>("notif-new", (e) => {
      const { items, silent } = e.payload;
      const icons = { ...state.icons };
      for (const n of items) if (n.icon) icons[n.appId] = n.icon;

      if (state.prefs.native) {
        for (const n of items) {
          if (silenced.has(n.appId)) continue;
          silenced.add(n.appId);
          invoke("banners_silence", { appId: n.appId }).catch(() => {});
        }
      }

      const known = new Set(state.items.map((n) => n.id));
      const list = [...items]
        .reverse()
        .filter((n) => !known.has(n.id))
        .concat(state.items)
        .slice(0, MAX);

      // muted apps are stored but never alert
      const loud = items.filter((n) => !state.prefs.muted.includes(n.appId));
      if (silent || !loud.length) {
        set({ items: list, icons });
        return;
      }

      clearTimeout(alertTimer);
      alertTimer = setTimeout(() => set({ alert: null }), getSettings().alertMs);
      set({
        items: list,
        icons,
        alert: loud[loud.length - 1],
        unread: state.unread + loud.length,
      });
    }),

    listen<number[]>("notif-gone", (e) => {
      const gone = new Set(e.payload);
      set({ items: state.items.filter((n) => !gone.has(n.id)) });
    }),
  ]);

  subsReady.then(() => {
    invoke("notif_start");
    // syncs on every launch, and undoes leftovers if the switch is off
    invoke("banners_set", { enabled: state.prefs.native }).catch(() => {});
  });

  return () => {
    clearTimeout(alertTimer);
    subsReady.then((fns) => fns.forEach((fn) => fn()));
  };
}

export const clearAlert = () => {
  clearTimeout(alertTimer);
  if (state.alert) set({ alert: null });
};

export function dismiss(id: number) {
  set({ items: state.items.filter((n) => n.id !== id) });
  invoke("notif_dismiss", { id }).catch(() => {});
}

export function dismissAll() {
  clearAlert();
  set({ items: [], unread: 0 });
  invoke("notif_clear").catch(() => {});
}

function savePrefs(prefs: Prefs) {
  set({ prefs });
  try {
    localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
  } catch {
    /* optional */
  }
}

export function toggleMute(appId: string) {
  const m = state.prefs.muted;
  savePrefs({
    ...state.prefs,
    muted: m.includes(appId) ? m.filter((x) => x !== appId) : [...m, appId],
  });
  if (state.alert?.appId === appId) clearAlert();
}

export const unmuteAll = () => savePrefs({ ...state.prefs, muted: [] });

export const togglePrivacy = () =>
  savePrefs({ ...state.prefs, hidePreview: !state.prefs.hidePreview });

export function toggleNative() {
  const native = !state.prefs.native;
  silenced.clear();
  savePrefs({ ...state.prefs, native });
  invoke("banners_set", { enabled: native }).catch(() => {});
}

// in-app alert (timer etc): never stored in the list, never unread, ignores mute and privacy
export function pushAlert(n: Pick<Notif, "app" | "appId" | "title" | "body">, ms = 8000) {
  clearTimeout(alertTimer);
  alertTimer = setTimeout(() => set({ alert: null }), ms);
  const now = Date.now();
  set({ alert: { ...n, id: now, time: now, own: true } });
}

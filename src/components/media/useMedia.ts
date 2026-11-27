import { useSyncExternalStore } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { processArt } from "./art";
import { type Lyrics, loadLyrics, lyricsKey, peekLyrics } from "./lyrics";

export type MediaInfo = {
  title: string;
  artist: string;
  album: string;
  appId: string;
  playing: boolean;
  durationMs: number;
  positionMs: number;
};

export type MediaState = MediaInfo & { syncedAt: number };

type Store = {
  info: MediaState | null;
  art: string | null;
  color: string; // keeps the last color so the gradient never flashes back
  lyrics: Lyrics | null;
  lyricsLoading: boolean;
};

let state: Store = {
  info: null,
  art: null,
  color: "hsl(195 100% 77%)",
  lyrics: null,
  lyricsLoading: false,
};
const subs = new Set<() => void>();
let stop: (() => void) | undefined;

function set(patch: Partial<Store>) {
  state = { ...state, ...patch };
  subs.forEach((fn) => fn());
}

// ---------- lyrics: one fetch per track, shared by everything ----------

let currentKey = "";
let lyricsCtl: AbortController | undefined;

function syncLyrics(info: MediaState | null) {
  const track =
    info && info.title && info.durationMs >= 1000
      ? {
          title: info.title,
          artist: info.artist,
          album: info.album,
          durationSec: Math.round(info.durationMs / 1000),
        }
      : null;

  const key = track ? lyricsKey(track) : "";
  if (key === currentKey) return;

  currentKey = key;
  lyricsCtl?.abort();
  lyricsCtl = undefined;

  if (!track) {
    set({ lyrics: null, lyricsLoading: false });
    return;
  }

  const cached = peekLyrics(key);
  if (cached !== undefined) {
    set({ lyrics: cached, lyricsLoading: false });
    return;
  }

  set({ lyrics: null, lyricsLoading: true });

  const ctl = new AbortController();
  lyricsCtl = ctl;
  const timer = setTimeout(() => ctl.abort(), 8000);

  loadLyrics(track, ctl.signal)
    .then((lyrics) => {
      if (lyricsCtl === ctl) set({ lyrics, lyricsLoading: false });
    })
    .catch(() => {
      // offline or timeout: show "not found", it isn't cached
      if (lyricsCtl === ctl) set({ lyrics: null, lyricsLoading: false });
    })
    .finally(() => clearTimeout(timer));
}

// ---------- Rust events ----------

function start() {
  let alive = true;
  let seq = 0;

  const ready = Promise.all([
    listen<MediaInfo | null>("media-update", (e) => {
      const info = e.payload
        ? { ...e.payload, syncedAt: performance.now() }
        : null;
      set({ info });
      syncLyrics(info);
    }),
    listen<string | null>("media-art", (e) => {
      const id = ++seq;

      if (!e.payload) {
        if (state.art) URL.revokeObjectURL(state.art);
        set({ art: null });
        return;
      }

      processArt(e.payload).then((a) => {
        // stale result (track changed again) or store stopped
        if (!alive || id !== seq) {
          if (a) URL.revokeObjectURL(a.url);
          return;
        }
        if (state.art) URL.revokeObjectURL(state.art);
        set({ art: a?.url ?? null, color: a?.color ?? state.color });
      });
    }),
  ]);

  // ask Rust to resend current state (events fired before we subscribed)
  ready.then(() => {
    if (alive) invoke("media_refresh");
  });

  return () => {
    alive = false;
    lyricsCtl?.abort();
    ready.then((fns) => fns.forEach((fn) => fn()));
  };
}

function subscribe(cb: () => void) {
  subs.add(cb);
  if (subs.size === 1) stop = start();

  return () => {
    subs.delete(cb);
    if (subs.size === 0) {
      stop?.();
      stop = undefined;
    }
  };
}

/** Subscribe to a slice: the component only re-renders when that slice changes. */
export function useMedia<T>(select: (s: Store) => T): T {
  return useSyncExternalStore(subscribe, () => select(state));
}

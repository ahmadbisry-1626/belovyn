import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";

export type Settings = {
  hour12: boolean;
  weekStart: 0 | 1;
  alertMs: number;
  hoverMs: number;
  topOffset: number;
  monitor: number;
  eyes: "lively" | "calm" | "still";
  glow: boolean;
  motion: "auto" | "off";
  lyrics: boolean;
  fullscreenHide: boolean;
};

const DEFAULTS: Settings = {
  hour12: false,
  weekStart: 1,
  alertMs: 4000,
  hoverMs: 0,
  topOffset: 10,
  monitor: 0,
  eyes: "lively",
  glow: true,
  motion: "auto",
  lyrics: true,
  fullscreenHide: true,
};

const KEY = "app.settings";

function load(): Settings {
  try {
    return { ...DEFAULTS, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
  } catch {
    return DEFAULTS;
  }
}

let state = load();
const subs = new Set<() => void>();

const subscribe = (f: () => void) => {
  subs.add(f);
  return () => subs.delete(f);
};

function applyDom() {
  const root = document.documentElement;
  root.dataset.eyes = state.eyes;
  root.dataset.glow = state.glow ? "on" : "off";
  root.dataset.motion = state.motion;
  root.dataset.flush = state.topOffset === 0 ? "on" : "off";
}

export function syncNative() {
  invoke("set_hover_delay", { ms: state.hoverMs }).catch(() => {});
  invoke("place_island", { offset: state.topOffset, monitor: state.monitor }).catch(
    (e) => console.warn("place_island failed", e),
  );
  invoke("set_fullscreen_hide", { enabled: state.fullscreenHide }).catch(() => {});
}

export const getSettings = () => state;

// selectors must return primitives
export const useSettings = <T,>(select: (s: Settings) => T): T =>
  useSyncExternalStore(subscribe, () => select(state));

export function setSetting<K extends keyof Settings>(key: K, value: Settings[K]) {
  if (state[key] === value) return;
  state = { ...state, [key]: value };
  try {
    localStorage.setItem(KEY, JSON.stringify(state));
  } catch {
    /* optional */
  }
  subs.forEach((f) => f());
  if (key === "hoverMs" || key === "topOffset" || key === "monitor") syncNative();
  applyDom();
  if (key === "hoverMs" || key === "topOffset" || key === "monitor" || key === "fullscreenHide") syncNative();
}

applyDom();

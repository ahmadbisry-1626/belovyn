import { useSyncExternalStore } from "react";

export type Unit = "c" | "f";

const KEY = "wx.unit";

function load(): Unit {
  try {
    return localStorage.getItem(KEY) === "f" ? "f" : "c";
  } catch {
    return "c";
  }
}

let unit: Unit = load();
const subs = new Set<() => void>();

const subscribe = (f: () => void) => {
  subs.add(f);
  return () => subs.delete(f);
};

export const useUnit = () => useSyncExternalStore(subscribe, () => unit);

export function toggleUnit() {
  unit = unit === "c" ? "f" : "c";
  try {
    localStorage.setItem(KEY, unit);
  } catch {
    /* optional */
  }
  subs.forEach((f) => f());
}

export const temp = (c: number, u: Unit) =>
  Math.round(u === "f" ? (c * 9) / 5 + 32 : c);

export const speed = (kmh: number, u: Unit) =>
  u === "f" ? `${Math.round(kmh * 0.621371)} mph` : `${Math.round(kmh)} km/h`;

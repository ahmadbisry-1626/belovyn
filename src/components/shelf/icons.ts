import { invoke } from "@tauri-apps/api/core";

export type Icon = {
  url: string;
  preview: boolean; // true = real preview (photo, PDF page...), false = file-type icon
};

const SIZE = 96;
const MAX_PARALLEL = 3;

const cache = new Map<string, Icon>();
const inflight = new Map<string, Promise<Icon | null>>();

// ---------- tiny concurrency limiter ----------

let running = 0;
const waiting: (() => void)[] = [];

function acquire(): Promise<void> {
  if (running < MAX_PARALLEL) {
    running++;
    return Promise.resolve();
  }
  return new Promise((resolve) =>
    waiting.push(() => {
      running++;
      resolve();
    }),
  );
}

function release() {
  running--;
  waiting.shift()?.();
}

// ---------- icons ----------

export const peekIcon = (path: string) => cache.get(path) ?? null;

export function getIcon(path: string): Promise<Icon | null> {
  const hit = cache.get(path);
  if (hit) return Promise.resolve(hit);

  let pending = inflight.get(path);
  if (!pending) {
    pending = acquire().then(async () => {
      try {
        const buf = new Uint8Array(
          await invoke<ArrayBuffer>("shelf_icon", { path, size: SIZE }),
        );
        const icon: Icon = {
          preview: buf[0] === 1,
          url: URL.createObjectURL(
            new Blob([buf.subarray(1)], { type: "image/png" }),
          ),
        };
        cache.set(path, icon);
        return icon;
      } catch {
        return null; // failures aren't cached, so a later retry can still work
      } finally {
        release();
        inflight.delete(path);
      }
    });
    inflight.set(path, pending);
  }
  return pending;
}

export function forgetIcon(path: string) {
  const icon = cache.get(path);
  if (icon) URL.revokeObjectURL(icon.url);
  cache.delete(path);
}

// ---------- one shared observer for every tile ----------

const watchers = new Map<Element, () => void>();
let io: IntersectionObserver | undefined;

/** Calls cb once, the first time the element scrolls into view. */
export function onVisible(el: Element, cb: () => void) {
  io ??= new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        if (!e.isIntersecting) continue;
        const fn = watchers.get(e.target);
        if (fn) {
          watchers.delete(e.target);
          io?.unobserve(e.target);
          fn();
        }
      }
    },
    { rootMargin: "60px" },
  );

  watchers.set(el, cb);
  io.observe(el);

  return () => {
    watchers.delete(el);
    io?.unobserve(el);
  };
}

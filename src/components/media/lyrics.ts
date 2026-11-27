import { useEffect, useState } from "react";
import type { MediaState } from "./useMedia";

export type Lyrics = { times: number[]; texts: string[] };

const API = "https://lrclib.net/api";

// ---------- LRC parser ----------

const PREFIX = /^(?:\s*\[\d{1,3}:\d{2}(?:[.:]\d{1,3})?\])+/;
const STAMP = /\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?\]/g;

export function parseLrc(raw: string): Lyrics | null {
  const rows: [number, string][] = [];

  for (const line of raw.split(/\r?\n/)) {
    const head = PREFIX.exec(line)?.[0];
    if (!head) continue; // metadata tags like [ar:...] land here

    const text = line.slice(head.length).trim() || "♪";

    for (const m of head.matchAll(STAMP)) {
      const ms =
        Number(m[1]) * 60000 +
        Number(m[2]) * 1000 +
        Number((m[3] ?? "0").padEnd(3, "0"));
      rows.push([ms, text]);
    }
  }

  if (!rows.length) return null;

  rows.sort((a, b) => a[0] - b[0]);
  return { times: rows.map((r) => r[0]), texts: rows.map((r) => r[1]) };
}

// ---------- LRCLIB ----------

type Hit = {
  syncedLyrics?: string | null;
  duration?: number;
  trackName?: string;
};

export type Track = {
  title: string;
  artist: string;
  album: string;
  durationSec: number;
};

const DURATION_TOL = 15; // music videos often have intros and outros

async function getJson<T>(url: string, signal: AbortSignal): Promise<T | null> {
  const res = await fetch(url, { signal });
  return res.ok ? ((await res.json()) as T) : null;
}

// compare titles ignoring case, spaces and punctuation (works for CJK too)
const norm = (s: string) => s.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "");

// "Song (feat. X)", "Song [Official Video]", "Song | Official" -> "Song"
const stripNoise = (s: string) =>
  s
    .replace(/\s*[(\[【].*?[)\]】]/g, "")
    .replace(/\s*[|｜].*$/, "")
    .replace(/\s+(?:ft|feat)\.?\s.*$/i, "")
    .trim();

// "Bruno Mars - Topic" / "BrunoMarsVEVO" -> channel noise removed
const cleanArtist = (s: string) =>
  s.replace(/\s*(?:-\s*Topic|VEVO)$/i, "").trim();

function candidates(t: Track) {
  const out: { track: string; artist: string }[] = [];
  const parts = t.title.split(/\s+[-\u2013\u2014]\s+/);

  if (parts.length >= 2) {
    // YouTube style: "Artist - Song (Official Video)"
    out.push({
      track: stripNoise(parts.slice(1).join(" - ")),
      artist: parts[0].trim(),
    });
    // Spotify style: "Song - Remastered 2011"
    out.push({ track: stripNoise(parts[0]), artist: cleanArtist(t.artist) });
  }
  out.push({ track: stripNoise(t.title), artist: cleanArtist(t.artist) });

  const seen = new Set<string>();
  return out.filter((c) => {
    const k = `${norm(c.track)}|${norm(c.artist)}`;
    if (!c.track || seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

// only accept a hit whose song title really matches; closest duration wins
function pickBest(list: Hit[] | null, track: string, durationSec: number): Hit | null {
  const want = norm(track);
  let best: Hit | null = null;
  let bestDiff = Infinity;

  for (const h of list ?? []) {
    if (!h.syncedLyrics) continue;

    const got = norm(h.trackName ?? "");
    const sameTitle =
      got === want ||
      (Math.min(got.length, want.length) >= 4 &&
        (got.includes(want) || want.includes(got)));
    if (!sameTitle) continue;

    const diff = durationSec && h.duration ? Math.abs(h.duration - durationSec) : 0;
    if (durationSec && diff > DURATION_TOL) continue;

    if (diff < bestDiff) {
      best = h;
      bestDiff = diff;
    }
  }
  return best;
}

async function fetchLyrics(t: Track, signal: AbortSignal): Promise<Lyrics | null> {
  // 1) exact match: great for Spotify (clean metadata). Browsers have no album, so skip.
  if (t.album) {
    const exact = await getJson<Hit>(
      `${API}/get?${new URLSearchParams({
        track_name: t.title,
        artist_name: t.artist,
        album_name: t.album,
        duration: String(t.durationSec),
      })}`,
      signal,
    );
    if (exact?.syncedLyrics) return parseLrc(exact.syncedLyrics);
  }

  // 2) fuzzy search, strict about the title
  for (const c of candidates(t)) {
    const list = await getJson<Hit[]>(
      `${API}/search?${new URLSearchParams({
        track_name: c.track,
        artist_name: c.artist,
      })}`,
      signal,
    );
    const hit = pickBest(list, c.track, t.durationSec);
    if (hit?.syncedLyrics) return parseLrc(hit.syncedLyrics);
  }

  return null;
}

// ---------- shared helpers ----------

// highlight a touch early, it feels more natural than exact timing
export const LEAD_MS = 250;

export function indexAt(times: number[], pos: number) {
  let lo = 0;
  let hi = times.length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (times[mid] <= pos) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans;
}

// ---------- tiny cache (last 8 tracks) ----------

const cache = new Map<string, Lyrics | null>();

function remember(key: string, value: Lyrics | null) {
  if (cache.size >= 8) cache.delete(cache.keys().next().value!);
  cache.set(key, value);
}

export const lyricsKey = (t: Track) =>
  `${t.title}\u0001${t.artist}\u0001${t.album}\u0001${t.durationSec}`;

/** undefined = never looked up, null = looked up and nothing found */
export const peekLyrics = (key: string) => cache.get(key);

export async function loadLyrics(t: Track, signal: AbortSignal): Promise<Lyrics | null> {
  const lyrics = await fetchLyrics(t, signal);
  remember(lyricsKey(t), lyrics); // network errors throw above, so they're never cached
  return lyrics;
}

// ---------- hook ----------

export function useLyrics(info: MediaState | null) {
  const title = info?.title ?? "";
  const artist = info?.artist ?? "";
  const album = info?.album ?? "";
  const durationSec = Math.round((info?.durationMs ?? 0) / 1000);

  // wait for a real duration before searching
  const key = title && durationSec > 0 ? `${title}\u0001${artist}\u0001${album}\u0001${durationSec}` : "";

  const [state, setState] = useState<{ key: string; lyrics: Lyrics | null } | null>(null);

  useEffect(() => {
    if (!key) return;

    const cached = cache.get(key);
    if (cached !== undefined) {
      setState({ key, lyrics: cached });
      return;
    }

    let alive = true;
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 8000);

    fetchLyrics({ title, artist, album, durationSec }, ctrl.signal)
      .then((lyrics) => {
        remember(key, lyrics);
        if (alive) setState({ key, lyrics });
      })
      .catch(() => {
        // offline or timeout: show "not found" but don't cache it
        if (alive) setState({ key, lyrics: null });
      })
      .finally(() => clearTimeout(timer));

    return () => {
      alive = false;
      ctrl.abort();
      clearTimeout(timer);
    };
    // key already encodes title/artist/album/duration
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  const ready = !!key && state?.key === key;
  return { lyrics: ready ? state!.lyrics : null, loading: !!key && !ready };
}

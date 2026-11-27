import { useCallback, useEffect, useRef, useState } from "react";

export type Place = { name: string; region: string; lat: number; lon: number };

export type Hour = { t: string; temp: number; code: number; isDay: boolean };
export type Day = { d: string; code: number; hi: number; lo: number };

export type Weather = {
  k: string;
  at: number;
  temp: number;
  feels: number;
  humidity: number;
  wind: number;
  code: number;
  isDay: boolean;
  hi: number;
  lo: number;
  rain: number;
  hours: Hour[];
  days: Day[];
};

export type Status = "idle" | "locating" | "loading" | "error";

const PLACE_KEY = "wx.place";
const DATA_KEY = "wx.data.v2";
const STALE_MS = 15 * 60_000;

function read<T>(key: string): T | null {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : null;
  } catch {
    return null;
  }
}

function write(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* storage unavailable, cache is optional */
  }
}

const keyOf = (p: Place) => `${p.lat.toFixed(2)},${p.lon.toFixed(2)}`;

async function getJson<T>(url: string, signal: AbortSignal): Promise<T> {
  const res = await fetch(url, { signal });
  if (!res.ok) throw new Error(String(res.status));
  return res.json() as Promise<T>;
}

type ForecastRes = {
  current: {
    time: string;
    temperature_2m: number;
    apparent_temperature: number;
    relative_humidity_2m: number;
    weather_code: number;
    wind_speed_10m: number;
    is_day: number;
  };
  hourly: {
    time: string[];
    temperature_2m: number[];
    weather_code: number[];
    is_day: number[];
  };
  daily: {
    time: string[];
    weather_code: number[];
    temperature_2m_max: number[];
    temperature_2m_min: number[];
    precipitation_probability_max: (number | null)[];
  };
};

async function fetchWeather(p: Place, signal: AbortSignal): Promise<Weather> {
  const q = new URLSearchParams({
    latitude: String(p.lat),
    longitude: String(p.lon),
    current:
      "temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m,is_day",
    hourly: "temperature_2m,weather_code,is_day",
    daily:
      "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max",
    forecast_days: "6",
    timezone: "auto",
  });
  const j = await getJson<ForecastRes>(
    `https://api.open-meteo.com/v1/forecast?${q}`,
    signal,
  );

  // times are the city's local time, so we slice the strings instead of
  // parsing them (no timezone bugs when the city differs from your PC)
  const hr = j.hourly;
  const from = Math.max(
    0,
    hr.time.findIndex((t) => t.startsWith(j.current.time.slice(0, 13))),
  );
  const hours: Hour[] = hr.time.slice(from, from + 8).map((t, i) => ({
    t: t.slice(11, 16),
    temp: hr.temperature_2m[from + i],
    code: hr.weather_code[from + i],
    isDay: hr.is_day[from + i] === 1,
  }));

  const dy = j.daily;
  const days: Day[] = dy.time.slice(1).map((d, i) => ({
    d,
    code: dy.weather_code[i + 1],
    hi: dy.temperature_2m_max[i + 1],
    lo: dy.temperature_2m_min[i + 1],
  }));

  return {
    k: keyOf(p),
    at: Date.now(),
    temp: j.current.temperature_2m,
    feels: j.current.apparent_temperature,
    humidity: j.current.relative_humidity_2m,
    wind: j.current.wind_speed_10m,
    code: j.current.weather_code,
    isDay: j.current.is_day === 1,
    hi: dy.temperature_2m_max[0],
    lo: dy.temperature_2m_min[0],
    rain: dy.precipitation_probability_max[0] ?? 0,
    hours,
    days,
  };
}

type GeoRes = {
  results?: {
    name: string;
    latitude: number;
    longitude: number;
    admin1?: string;
    country?: string;
  }[];
};

export async function searchPlaces(
  name: string,
  signal: AbortSignal,
): Promise<Place[]> {
  const q = new URLSearchParams({
    name,
    count: "5",
    language: "en",
    format: "json",
  });
  const j = await getJson<GeoRes>(
    `https://geocoding-api.open-meteo.com/v1/search?${q}`,
    signal,
  );

  return (j.results ?? []).map((r) => ({
    name: r.name,
    region: [r.admin1, r.country].filter(Boolean).join(", "),
    lat: r.latitude,
    lon: r.longitude,
  }));
}

type IpRes = {
  success: boolean;
  city?: string;
  region?: string;
  country?: string;
  latitude?: number;
  longitude?: number;
};

async function detectPlace(signal: AbortSignal): Promise<Place | null> {
  const j = await getJson<IpRes>(
    "https://ipwho.is/?fields=success,city,region,country,latitude,longitude",
    signal,
  );
  if (!j.success || j.latitude == null || j.longitude == null) return null;

  return {
    name: j.city ?? j.region ?? "My location",
    region: [j.region, j.country].filter(Boolean).join(", "),
    lat: j.latitude,
    lon: j.longitude,
  };
}

// `active` = island is expanded. Nothing runs while it is collapsed.
export function useWeather(active: boolean) {
  const [place, setPlace] = useState(() => read<Place>(PLACE_KEY));
  const [data, setData] = useState(() => read<Weather>(DATA_KEY));
  const [status, setStatus] = useState<Status>("idle");
  const [tick, setTick] = useState(0);
  const forced = useRef(false);
  const detected = useRef(false);

  const choose = useCallback((p: Place) => {
    setPlace(p);
    write(PLACE_KEY, p);
  }, []);

  const retry = useCallback(() => {
    forced.current = true;
    setTick((t) => t + 1);
  }, []);

  // first run: guess the city from the IP, once per session
  useEffect(() => {
    if (!active || place || detected.current) return;
    detected.current = true;
    setStatus("locating");

    detectPlace(new AbortController().signal)
      .then((p) => (p ? choose(p) : setStatus("idle")))
      .catch(() => setStatus("idle"));
  }, [active, place, choose]);

  // fetch only when expanded and the cache is stale
  useEffect(() => {
    if (!active || !place) return;
    const fresh =
      !!data && data.k === keyOf(place) && Date.now() - data.at < STALE_MS;
    if (fresh && !forced.current) return;
    forced.current = false;

    const ac = new AbortController();
    setStatus("loading");
    fetchWeather(place, ac.signal)
      .then((w) => {
        setData(w);
        write(DATA_KEY, w);
        setStatus("idle");
      })
      .catch(() => {
        if (!ac.signal.aborted) setStatus("error");
      });

    return () => ac.abort();
  }, [active, place, data, tick]);

  const current = place && data?.k === keyOf(place) ? data : null;
  return { place, data: current, status, choose, retry };
}

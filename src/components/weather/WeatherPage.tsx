import { useEffect, useState } from "react";
import {
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  Droplets,
  MapPin,
  Search,
  Thermometer,
  Umbrella,
  Wind,
  RefreshCw,
  type LucideIcon
} from "lucide-react";
import { conditionOf } from "./conditions";
import { searchPlaces, useWeather, type Place } from "./weather";
import { speed, temp, toggleUnit, useUnit } from "./units";

const timeFmt = new Intl.DateTimeFormat("en-GB", {
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});
const round = Math.round;

function Stat({
  icon: Icon,
  label,
  value,
}: {
  icon: LucideIcon;
  label: string;
  value: string;
}) {
  return (
    <div className="wx-stat">
      <span className="wx-stat-label">
        <Icon size={12} />
        {label}
      </span>
      <strong>{value}</strong>
    </div>
  );
}

function CitySearch({
  onPick,
  onBack,
}: {
  onPick: (p: Place) => void;
  onBack: () => void;
}) {
  const [q, setQ] = useState("");
  const [found, setFound] = useState<{ q: string; list: Place[] } | null>(null);
  const name = q.trim();

  useEffect(() => {
    if (name.length < 2) return;
    const ac = new AbortController();
    const id = setTimeout(() => {
      searchPlaces(name, ac.signal)
        .then((list) => setFound({ q: name, list }))
        .catch(() => {
          if (!ac.signal.aborted) setFound({ q: name, list: [] });
        });
    }, 350);

    return () => {
      clearTimeout(id);
      ac.abort();
    };
  }, [name]);

  const list = found?.q === name ? found.list : null;

  return (
    <div className="wx-search">
      <div className="wx-search-bar">
        <button className="wx-back" aria-label="Back" onClick={onBack}>
          <ArrowLeft size={14} />
        </button>
        <label className="wx-input">
          <Search size={13} />
          <input
            autoFocus
            value={q}
            placeholder="Search city"
            spellCheck={false}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") onBack();
              if (e.key === "Enter" && list?.[0]) onPick(list[0]);
            }}
          />
        </label>
      </div>

      {name.length < 2 ? (
        <p className="wx-hint">Type a city name</p>
      ) : list === null ? (
        <p className="wx-hint">Searching...</p>
      ) : list.length === 0 ? (
        <p className="wx-hint">No city found</p>
      ) : (
        <div className="wx-results">
          {list.map((p) => (
            <button
              key={`${p.lat},${p.lon}`}
              className="wx-result"
              onClick={() => onPick(p)}
            >
              <span>{p.name}</span>
              <small>{p.region}</small>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export default function WeatherPage({ expanded }: { expanded: boolean }) {
  const { place, data, status, choose, retry } = useWeather(expanded);
  const [searching, setSearching] = useState(false);
  const [page, setPage] = useState(0);
  const unit = useUnit();
  const deg = (c: number) => `${temp(c, unit)}°`;
  const dayFmt = new Intl.DateTimeFormat("en-US", { weekday: "short" });

  if (searching) {
    return (
      <CitySearch
        onBack={() => setSearching(false)}
        onPick={(p) => {
          choose(p);
          setSearching(false);
        }}
      />
    );
  }

  const cond = data ? conditionOf(data.code, data.isDay) : null;
  const stamp = data ? timeFmt.format(data.at) : "";
  const loading = status === "loading";
  const stale = !!data && status === "error";
  const caption = loading
    ? "Updating..."
    : stale
      ? `Offline · ${stamp}`
      : data
        ? `Updated ${stamp}`
        : "";

  let body: React.ReactNode;

  if (data && cond) {
    const { Icon } = cond;
    body = (
      <div className="wx-body">
        <div className="wx-top">
          <div className="wx-now">
            <div className="wx-temp">
              <Icon size={34} strokeWidth={1.5} />
              <strong>{deg(data.temp)}</strong>
            </div>
            <span className="wx-cond">
              {cond.label}
              <small>
                H {deg(data.hi)} · L {deg(data.lo)}
              </small>
            </span>
          </div>

          <div className="wx-stats">
            <Stat icon={Thermometer} label="Feels like" value={deg(data.feels)} />
            <Stat icon={Droplets} label="Humidity" value={`${round(data.humidity)}%`} />
            <Stat icon={Wind} label="Wind" value={speed(data.wind, unit)} />
            <Stat icon={Umbrella} label="Rain" value={`${round(data.rain)}%`} />
          </div>
        </div>

        <div className="wx-fc">
          <button
            className="wx-arrow"
            aria-label="Hourly forecast"
            disabled={page === 0}
            onClick={() => setPage(0)}
          >
            <ChevronLeft size={16} />
          </button>

          <div key={page} className="wx-row">
            {page === 0
              ? data.hours.slice(0, 5).map((h, i) => {
                  const c = conditionOf(h.code, h.isDay);
                  return (
                    <div key={h.t} className={`wx-cell${i === 0 ? " now" : ""}`}>
                      <span>{i === 0 ? "Now" : h.t}</span>
                      <c.Icon size={20} style={{ color: c.color }} />
                      <strong>{deg(h.temp)}</strong>
                    </div>
                  );
                })
              : data.days.map((d) => {
                  const c = conditionOf(d.code, true);
                  return (
                    <div key={d.d} className="wx-cell">
                      <span>{dayFmt.format(new Date(`${d.d}T12:00`))}</span>
                      <c.Icon size={20} style={{ color: c.color }} />
                      <strong>
                        {deg(d.hi)}
                        <small>{deg(d.lo)}</small>
                      </strong>
                    </div>
                  );
                })}
          </div>

          <button
            className="wx-arrow"
            aria-label="5 day forecast"
            disabled={page === 1}
            onClick={() => setPage(1)}
          >
            <ChevronRight size={16} />
          </button>
        </div>
      </div>
    );
  } else if (!place) {
    body = (
      <div className="wx-state">
        {status === "locating" ? (
          <span>Finding your city...</span>
        ) : (
          <>
            <span>Pick a city to see the weather</span>
            <button onClick={() => setSearching(true)}>Search city</button>
          </>
        )}
      </div>
    );
  } else if (status === "error") {
    body = (
      <div className="wx-state">
        <span>Couldn't load the weather</span>
        <button onClick={retry}>Retry</button>
      </div>
    );
  } else {
    body = (
      <div className="wx-state">
        <span>Loading weather...</span>
      </div>
    );
  }

  return (
    <div
      className={`wx-page${stale ? " stale" : ""}`}
      style={cond ? ({ "--wc": cond.color } as React.CSSProperties) : undefined}
    >
      <header className="wx-head">
        <button className="wx-place" onClick={() => setSearching(true)}>
          <MapPin size={12} />
          <span>{place?.name ?? "Set location"}</span>
        </button>

        <div className="wx-tools">
          <span className="wx-updated">{caption}</span>
          <button className="wx-tool" aria-label="Switch temperature unit" onClick={toggleUnit}>
            °{unit.toUpperCase()}
          </button>
          <button
            className={`wx-tool${loading ? " spin" : ""}`}
            aria-label="Refresh weather"
            disabled={!place || loading}
            onClick={retry}
          >
            <RefreshCw size={12} />
          </button>
        </div>
      </header>
      {body}
    </div>
  );
}

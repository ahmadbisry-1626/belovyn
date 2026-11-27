import { useEffect, useMemo, useState } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { useSettings } from "../../settings";

const dowFor = (ws: number) =>
  Array.from({ length: 7 }, (_, i) =>
    shortFmt.format(new Date(2023, 0, 1 + ((i + ws) % 7))).slice(0, 2),
  );
const DAY_MS = 86_400_000;

const titleFmt = new Intl.DateTimeFormat("en-US", {
  month: "long",
  year: "numeric",
});
const weekdayFmt = new Intl.DateTimeFormat("en-US", { weekday: "long" });
const shortFmt = new Intl.DateTimeFormat("en-US", { weekday: "short" });
const relFmt = new Intl.RelativeTimeFormat("en", { numeric: "auto" });

const dayStart = (d = new Date()) =>
  new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();

const monthStart = (t: number) => {
  const d = new Date(t);
  return new Date(d.getFullYear(), d.getMonth(), 1).getTime();
};

function buildCells(view: number, ws: number) {
  const first = new Date(view);
  const month = first.getMonth();
  const offset = (first.getDay() - ws + 7) % 7;

  return Array.from({ length: 42 }, (_, i) => {
    const d = new Date(first.getFullYear(), month, 1 - offset + i);
    return { t: d.getTime(), day: d.getDate(), out: d.getMonth() !== month };
  });
}

export default function CalendarPage() {
  const [today, setToday] = useState(dayStart);
  const [selected, setSelected] = useState(today);
  const [view, setView] = useState(() => monthStart(today));
  const ws = useSettings((s) => s.weekStart);
  const dow = useMemo(() => dowFor(ws), [ws]);
  const cells = useMemo(() => buildCells(view, ws), [view, ws]);

  // roll "today" over at midnight
  useEffect(() => {
    const next = new Date();
    next.setHours(24, 0, 1, 0);
    const id = setTimeout(
      () => setToday(dayStart()),
      next.getTime() - Date.now(),
    );
    return () => clearTimeout(id);
  }, [today]);

  const shift = (n: number) =>
    setView((v) => {
      const d = new Date(v);
      return new Date(d.getFullYear(), d.getMonth() + n, 1).getTime();
    });

  const goToday = () => {
    setSelected(today);
    setView(monthStart(today));
  };

  const onGridClick = (e: React.MouseEvent) => {
    const raw = (e.target as HTMLElement).closest<HTMLElement>("[data-t]")
      ?.dataset.t;
    if (!raw) return;
    const t = Number(raw);
    setSelected(t);
    if (monthStart(t) !== view) setView(monthStart(t));
  };

  const sel = new Date(selected);
  const rel = relFmt.format(Math.round((selected - today) / DAY_MS), "day");
  const atToday = selected === today && view === monthStart(today);

  return (
    <div className="cal-page">
      <aside className="cal-side">
        <span className="cal-weekday">{weekdayFmt.format(sel)}</span>
        <strong className="cal-day">{sel.getDate()}</strong>
        <span className="cal-month">{titleFmt.format(sel)}</span>
        <button className="cal-rel" onClick={goToday} disabled={atToday}>
          {rel[0].toUpperCase() + rel.slice(1)}
        </button>
      </aside>

      <section className="cal-main">
        <header className="cal-head">
          <span className="cal-title">{titleFmt.format(view)}</span>
          <div className="cal-nav">
            <button aria-label="Previous month" onClick={() => shift(-1)}>
              <ChevronLeft size={14} />
            </button>
            <button aria-label="Next month" onClick={() => shift(1)}>
              <ChevronRight size={14} />
            </button>
          </div>
        </header>

        <div className="cal-grid" onClick={onGridClick}>
          {dow.map((d, i) => (
            <span key={i} className="cal-dow">
              {d}
            </span>
          ))}
          {cells.map((c) => (
            <button
              key={c.t}
              data-t={c.t}
              aria-current={c.t === today ? "date" : undefined}
              className={`cal-cell${c.out ? " out" : ""}${c.t === today ? " today" : ""}${c.t === selected ? " sel" : ""}`}
            >
              {c.day}
            </button>
          ))}
        </div>
      </section>
    </div>
  );
}

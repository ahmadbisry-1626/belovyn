import { useEffect, useRef, useState, useMemo } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import {
  CalendarDays,
  CloudSun,
  Layers,
  Music,
  Wrench,
  Bell,
  Timer,
  Settings as Cog,
} from "lucide-react";
import ToolsDashboard from "./components/tools/ToolsDashboard";
import DrawOverlay from "./components/tools/DrawOverlay";
import { useMedia } from "./components/media/useMedia";
import MediaPage from "./components/media/MediaPage";
import { useLyricLine } from "./components/media/useLyricLine";
import ShelfPage from "./components/shelf/ShelfPage";
import { addPaths, setDragging, useShelf } from "./components/shelf/shelf";
import CalendarPage from "./components/calendar/CalendarPage";
import WeatherPage from "./components/weather/WeatherPage";
import { conditionOf } from "./components/weather/conditions";
import type { Place, Weather } from "./components/weather/weather";
import NotificationsPage from "./components/notifications/NotificationsPage";
import {
  markRead,
  startNotifs,
  useNotifs,
} from "./components/notifications/notifs";
import { temp, useUnit } from "./components/weather/units";
import SettingsPage from "./components/settings/SettingsPage";
import { useSettings, syncNative } from "./settings";

const tabs = [
  { id: "tools", label: "Tools", icon: Wrench },
  { id: "media", label: "Media", icon: Music },
  { id: "notifs", label: "Alerts", icon: Bell },
  { id: "shelf", label: "Shelf", icon: Layers },
  { id: "calendar", label: "Calendar", icon: CalendarDays },
  { id: "weather", label: "Weather", icon: CloudSun },
];

const tallPages = ["system", "notes", "clipboard", "timer"];

// one row of tiles fits in the normal 240px island
const SHELF_ONE_ROW = 6;

const isDrawOverlay =
  new URLSearchParams(window.location.search).get("window") === "draw-overlay";

const DEFAULT_W = 155;
const MIN_W = 180;
const MAX_W = 460;
// island padding (32) + cover (34) + eyes (23) + gap (14) + a little slack
const CHROME = 107;
const LYRIC_FONT =
  '600 13px Fredoka Variable, "Yu Gothic UI", "Malgun Gothic", "Microsoft YaHei UI", sans-serif';

let measureCtx: CanvasRenderingContext2D | null | undefined;

function textWidth(text: string) {
  if (measureCtx === undefined) {
    measureCtx = document.createElement("canvas").getContext("2d");
  }
  if (!measureCtx) return text.length * 8;
  measureCtx.font = LYRIC_FONT;
  return measureCtx.measureText(text).width;
}

const timeFmts = {
  h24: new Intl.DateTimeFormat("en-GB", {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }),
  h12: new Intl.DateTimeFormat("en-US", {
    hour: "numeric",
    minute: "2-digit",
    hour12: true,
  }),
};

const dateFmt = new Intl.DateTimeFormat("en-US", {
  weekday: "short",
  day: "numeric",
  month: "short",
});

// re-renders once per minute, only while active
function useMinute(active: boolean) {
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    if (!active) return;
    let id: ReturnType<typeof setTimeout>;
    const tick = () => {
      setNow(Date.now());
      id = setTimeout(tick, 60_000 - (Date.now() % 60_000) + 50);
    };
    tick();
    return () => clearTimeout(id);
  }, [active]);

  return now;
}

// reads the weather cache on expand, never fetches
function useGlance(active: boolean) {
  return useMemo(() => {
    if (!active) return null;
    try {
      const w = JSON.parse(
        localStorage.getItem("wx.data.v2") ?? "null",
      ) as Weather | null;
      const p = JSON.parse(
        localStorage.getItem("wx.place") ?? "null",
      ) as Place | null;
      return w && p ? { w, city: p.name } : null;
    } catch {
      return null;
    }
  }, [active]);
}

function IslandHeader({
  expanded,
  islandRef,
  onSettings,
}: {
  expanded: boolean;
  islandRef: React.RefObject<HTMLDivElement | null>;
  onSettings: () => void;
  }) {
  const lyricsOn = useSettings((s) => s.lyrics);
  const hour12 = useSettings((s) => s.hour12);
  const playing = useMedia((s) => !!s.info?.playing);
  const title = useMedia((s) => s.info?.title ?? null);
  const art = useMedia((s) => s.art);
  const line = useLyricLine(playing && lyricsOn);
  const alert = useNotifs((s) => s.alert);
  const alertIcon = useNotifs((s) =>
    s.alert ? (s.icons[s.alert.appId] ?? null) : null,
  );
  const now = useMinute(expanded);
  const glance = useGlance(expanded);
  const hidePreview = useNotifs((s) => s.prefs.hidePreview);
  const unit = useUnit();

  const priv = hidePreview && !alert?.own;
  const alertTitle = alert ? (priv ? alert.app : alert.title) : "";
  const preview = alert
    ? priv
      ? "New notification"
      : alert.body.split("\n")[0]
    : "";
  const lyric = playing && lyricsOn ? (line ?? title) : null;

  const text = alert ? `${alertTitle} ${preview}` : lyric;
  const raw = text ? Math.ceil(textWidth(text)) + CHROME : DEFAULT_W;
  const width = text ? Math.min(MAX_W, Math.max(MIN_W, raw)) : DEFAULT_W;
  const clipped = !!lyric && !alert && raw > MAX_W;

  // keep the CSS width and Rust's hover area in sync
  useEffect(() => {
    islandRef.current?.style.setProperty("--cw", `${width}px`);
    invoke("set_collapsed_width", { width });
  }, [width, islandRef]);

  if (expanded) {
    const cond = glance && conditionOf(glance.w.code, glance.w.isDay);
    return (
      <header className="island-header open">
        <div className="hdr-left">
          <button
            className="hdr-gear"
            aria-label="Settings"
            onClick={onSettings}
          >
            <Cog size={14} />
          </button>
          <div className="hdr-side">
            <strong>{timeFmts[hour12 ? "h12" : "h24"].format(now)}</strong>
            <small>{dateFmt.format(now)}</small>
          </div>
        </div>

        <div
          className={`eyes${playing ? " vibing" : ""}${alert ? " alert" : ""}`}
        >
          <div className="eye" />
          <div className="eye" />
        </div>

        <div className="hdr-side right">
          {alert ? (
            <div key={alert.id} className="hdr-notif">
              {alertIcon ? (
                <img
                  className="mini-art"
                  src={alertIcon}
                  alt=""
                  draggable={false}
                />
              ) : (
                <span className="mini-art mini-art-empty">
                  {alert.own ? <Timer size={13} /> : <Bell size={13} />}
                </span>
              )}
              <span className="hdr-notif-text">
                <strong>{alertTitle}</strong>
                <small>{preview}</small>
              </span>
            </div>
          ) : (
            glance &&
            cond && (
              <>
                <strong>
                  <cond.Icon size={14} style={{ color: cond.color }} />
                  {temp(glance.w.temp, unit)}°
                </strong>
                <small>{glance.city}</small>
              </>
            )
          )}
        </div>
      </header>
    );
  }

  return (
    <header className={`island-header${text ? "" : " idle"}`}>
      {alert ? (
        <div key={alert.id} className="island-notif">
          {alertIcon ? (
            <img
              className="mini-art"
              src={alertIcon}
              alt=""
              draggable={false}
            />
          ) : (
            <span className="mini-art mini-art-empty">
              {alert.own ? <Timer size={13} /> : <Bell size={13} />}
            </span>
          )}
          <span className="notif-text">
            <strong>{alertTitle}</strong>
            {preview && <span>{preview}</span>}
          </span>
        </div>
      ) : lyric ? (
        <>
          {art ? (
            <img className="mini-art" src={art} alt="" draggable={false} />
          ) : (
            <span className="mini-art mini-art-empty">
              <Music size={13} />
            </span>
          )}
          <span key={lyric} className={`island-lyric${clipped ? " clip" : ""}`}>
            {lyric}
          </span>
        </>
      ) : null}

      <div className={`eyes${playing ? " vibing" : ""}`}>
        <div className="eye" />
        <div className="eye" />
      </div>
    </header>
  );
}

function Island() {
  const [expanded, setExpanded] = useState(false);
  const [activeTab, setActiveTab] = useState("tools");
  const [toolPage, setToolPage] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const islandRef = useRef<HTMLDivElement>(null);
  const alertId = useNotifs((s) => s.alert?.id ?? 0);
  // no need to alert when you are already looking at the Alerts tab
  const alerting = alertId !== 0 && !expanded;

  // these only re-render the island when the true/false answer flips
  const hasMedia = useMedia((s) => !!s.info);
  const shelfFull = useShelf((s) => s.items.length > SHELF_ONE_ROW);

  const showingToolPage = toolPage !== null;
  const activeIndex = tabs.findIndex((t) => t.id === activeTab);

  const tall =
    (toolPage !== null && tallPages.includes(toolPage)) ||
    (activeTab === "media" && hasMedia) ||
    (activeTab === "shelf" && shelfFull) ||
    activeTab === "calendar" ||
    activeTab === "weather" ||
    activeTab === "notifs" ||
    settingsOpen;

  const unread = useNotifs((s) => s.unread > 0);

  // opening the tab counts as reading
  useEffect(() => {
    if (expanded && activeTab === "notifs" && unread) markRead();
  }, [expanded, activeTab, unread]);

  useEffect(() => {
    const subs = Promise.all([
      listen("island-enter", () => setExpanded(true)),
      listen("island-leave", () => {
        setSettingsOpen(false);
        setExpanded(false);
        setDragging(false); // a drag can end by leaving the island
      }),
    ]);

    return () => {
      subs.then((fns) => fns.forEach((fn) => fn()));
    };
  }, []);

  // drag files onto the island: switch to Shelf, show the drop zone, pin on drop
  useEffect(() => {
    type DragPayload = { paths?: string[] };

    const subs = Promise.all([
      listen<DragPayload>("tauri://drag-enter", (e) => {
        if (!e.payload.paths?.length) return; // text or images from a browser
        setToolPage(null);
        setActiveTab("shelf");
        setDragging(true);
      }),
      listen("tauri://drag-leave", () => setDragging(false)),
      listen<DragPayload>("tauri://drag-drop", (e) => {
        setDragging(false);
        if (e.payload.paths?.length) addPaths(e.payload.paths);
      }),
    ]);

    return () => {
      subs.then((fns) => fns.forEach((fn) => fn()));
    };
  }, []);

  useEffect(() => startNotifs(), []);

  useEffect(() => {
    syncNative();
    const id = setTimeout(syncNative, 400);
    return () => clearTimeout(id);
  }, []);

  return (
    <main className="playground">
      <div
        ref={islandRef}
        className={`island ${expanded ? "expanded" : ""} ${tall ? "system-expanded" : ""} ${alerting ? "alerting" : ""}`}
      >
        {alerting && <i key={alertId} className="island-flash" />}
        <IslandHeader
          expanded={expanded}
          islandRef={islandRef}
          onSettings={() => setSettingsOpen(true)}
        />

        <section className="island-content">
          {!showingToolPage && !settingsOpen && (
            <nav className="island-tabs">
              <div
                className="tabs-pill"
                style={{ "--i": activeIndex } as React.CSSProperties}
              >
                <span className="tabs-glider" />

                {tabs.map((tab) => {
                  const Icon = tab.icon;

                  return (
                    <button
                      key={tab.id}
                      className={`tab ${activeTab === tab.id ? "active" : ""}`}
                      onClick={() => setActiveTab(tab.id)}
                    >
                      <Icon size={14} />
                      {tab.label}
                      {tab.id === "notifs" && unread && (
                        <i className="tab-dot" />
                      )}
                    </button>
                  );
                })}
              </div>
            </nav>
          )}

          <div className="tab-content">
            {settingsOpen && (
              <SettingsPage onBack={() => setSettingsOpen(false)} />
            )}
            {!settingsOpen && (
              <>
                {activeTab === "tools" && (
                  <ToolsDashboard onPageChange={setToolPage} />
                )}
                {activeTab === "media" && <MediaPage expanded={expanded} />}
                {activeTab === "notifs" && <NotificationsPage />}
                {activeTab === "shelf" && <ShelfPage expanded={expanded} />}
                {activeTab === "calendar" && <CalendarPage />}
                {activeTab === "weather" && <WeatherPage expanded={expanded} />}
              </>
            )}
          </div>
        </section>
      </div>
    </main>
  );
}

export default function App() {
  return isDrawOverlay ? <DrawOverlay /> : <Island />;
}

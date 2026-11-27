import { useEffect, useMemo, useState } from "react";
import {
  dismiss,
  dismissAll,
  toggleMute,
  togglePrivacy,
  unmuteAll,
  useNotifs,
  toggleNative,
  type Notif,
} from "./notifs";
import {
  Bell,
  BellOff,
  Eye,
  EyeOff,
  Monitor,
  MonitorOff,
  Trash2,
  X,
} from "lucide-react";

function ago(t: number, now: number) {
  const m = Math.max(0, Math.floor((now - t) / 60_000));
  if (m < 1) return "now";
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  return h < 24 ? `${h}h` : `${Math.floor(h / 24)}d`;
}

export default function NotificationsPage() {
  const items = useNotifs((s) => s.items);
  const icons = useNotifs((s) => s.icons);
  const [now, setNow] = useState(Date.now);
  const muted = useNotifs((s) => s.prefs.muted);
  const hide = useNotifs((s) => s.prefs.hidePreview);
  const native = useNotifs((s) => s.prefs.native);
  const OUT_MS = 220;
  const [leaving, setLeaving] = useState<Set<number>>(new Set());
  // rows that existed when the tab opened skip the enter animation
  const [initial] = useState(() => new Set(items.map((n) => n.id)));

  const leave = (ids: number[], done: () => void) => {
    setLeaving((s) => new Set([...s, ...ids]));
    setTimeout(() => {
      done();
      setLeaving((s) => {
        const next = new Set(s);
        ids.forEach((id) => next.delete(id));
        return next;
      });
    }, OUT_MS);
  };

  // relative times refresh once a minute, only while this tab is open
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 60_000);
    return () => clearInterval(id);
  }, []);

  const groups = useMemo(() => {
    const map = new Map<string, { app: string; list: Notif[] }>();
    for (const n of items) {
      const g = map.get(n.appId);
      if (g) g.list.push(n);
      else map.set(n.appId, { app: n.app, list: [n] });
    }
    return [...map.entries()];
  }, [items]);

  return (
    <div className="nt-page">
      <header className="nt-header">
        <div className="nt-title">
          <Bell size={14} />
          <strong>Notifications</strong>
          <span className="nt-count">{items.length}</span>
        </div>
        <div className="nt-actions">
          {muted.length > 0 && (
            <button
              className="nt-chip"
              onClick={unmuteAll}
              title="Unmute all apps"
            >
              Muted {muted.length}
            </button>
          )}
          <button
            className={`nt-tool${native ? " on" : ""}`}
            aria-label="Show notifications only in the island"
            title={native ? "Windows popups are hidden" : "Hide Windows popups"}
            onClick={toggleNative}
          >
            {native ? <MonitorOff size={13} /> : <Monitor size={13} />}
          </button>
          <button
            className={`nt-tool${hide ? " on" : ""}`}
            aria-label="Hide previews in the notch"
            title={
              hide
                ? "Previews hidden in the notch"
                : "Hide previews in the notch"
            }
            onClick={togglePrivacy}
          >
            {hide ? <EyeOff size={13} /> : <Eye size={13} />}
          </button>
          <button
            className="nt-clear"
            disabled={!items.length}
            onClick={() => leave(items.map((n) => n.id), dismissAll)}
          >
            <Trash2 size={12} />
            Clear all
          </button>
        </div>
      </header>

      {items.length === 0 ? (
        <div className="nt-empty">
          <span className="nt-empty-icon">
            <BellOff size={20} />
          </span>
          <strong>All caught up</strong>
          <span>New notifications will show up here</span>
        </div>
      ) : (
        <div className="nt-list">
          {groups.map(([appId, g]) => (
            <section key={appId} className="nt-group">
              <div className="nt-group-head">
                <span className="nt-app">{g.app}</span>
                <button
                  className={`nt-mute${muted.includes(appId) ? " on" : ""}`}
                  aria-label={
                    muted.includes(appId) ? `Unmute ${g.app}` : `Mute ${g.app}`
                  }
                  title={
                    muted.includes(appId)
                      ? "Muted in the notch"
                      : "Mute in the notch"
                  }
                  onClick={() => toggleMute(appId)}
                >
                  {muted.includes(appId) ? (
                    <BellOff size={11} />
                  ) : (
                    <Bell size={11} />
                  )}
                </button>
              </div>
              {g.list.map((n) => (
                <div
                  key={n.id}
                  className={`nt-item${initial.has(n.id) ? "" : " fresh"}${leaving.has(n.id) ? " out" : ""}`}
                >
                  <div className="nt-item-in">
                    <button
                      className="nt-row"
                      aria-label={`Dismiss ${n.title}`}
                      onClick={() => leave([n.id], () => dismiss(n.id))}
                    >
                      {icons[appId] ? (
                        <img
                          className="nt-icon"
                          src={icons[appId]}
                          alt=""
                          draggable={false}
                        />
                      ) : (
                        <span className="nt-icon nt-icon-empty">
                          <Bell size={13} />
                        </span>
                      )}
                      <span className="nt-text">
                        <strong>{n.title}</strong>
                        {n.body && <span>{n.body.split("\n")[0]}</span>}
                      </span>
                      <span className="nt-side">
                        <small>{ago(n.time, now)}</small>
                        <X size={13} />
                      </span>
                    </button>
                  </div>
                </div>
              ))}
            </section>
          ))}
        </div>
      )}
    </div>
  );
}

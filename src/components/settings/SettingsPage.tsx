import { ArrowLeft, Power } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { setSetting, useSettings } from "../../settings";
import {
  toggleNative,
  togglePrivacy,
  unmuteAll,
  useNotifs,
} from "../notifications/notifs";
import { useEffect, useState } from "react";

function Switch({
  on,
  onClick,
  label,
}: {
  on: boolean;
  onClick: () => void;
  label: string;
}) {
  return (
    <button
      className={`st-switch${on ? " on" : ""}`}
      role="switch"
      aria-checked={on}
      aria-label={label}
      onClick={onClick}
    >
      <i />
    </button>
  );
}

function Seg<T extends string | number | boolean>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: { label: string; value: T }[];
  onChange: (v: T) => void;
}) {
  return (
    <div className="st-seg">
      {options.map((o) => (
        <button
          key={o.label}
          className={o.value === value ? "active" : ""}
          onClick={() => onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

function Row({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <div className="st-row">
      <div className="st-label">
        <span>{label}</span>
        {hint && <small>{hint}</small>}
      </div>
      {children}
    </div>
  );
}

export default function SettingsPage({ onBack }: { onBack: () => void }) {
  const hour12 = useSettings((s) => s.hour12);
  const weekStart = useSettings((s) => s.weekStart);
  const alertMs = useSettings((s) => s.alertMs);
  const native = useNotifs((s) => s.prefs.native);
  const hidePreview = useNotifs((s) => s.prefs.hidePreview);
  const muted = useNotifs((s) => s.prefs.muted.length);
  const [auto, setAuto] = useState(false);
  const hoverMs = useSettings((s) => s.hoverMs);
  const topOffset = useSettings((s) => s.topOffset);
  const monitor = useSettings((s) => s.monitor);
  const [screens, setScreens] = useState(1);
  const eyes = useSettings((s) => s.eyes);
  const glow = useSettings((s) => s.glow);
  const motion = useSettings((s) => s.motion);
  const lyrics = useSettings((s) => s.lyrics);
  const fullscreenHide = useSettings((s) => s.fullscreenHide);

  useEffect(() => {
    invoke<number>("monitor_count")
      .then(setScreens)
      .catch(() => {});
  }, []);

  useEffect(() => {
    invoke<boolean>("autostart_get")
      .then(setAuto)
      .catch(() => {});
  }, []);

  const toggleAuto = () => {
    const next = !auto;
    setAuto(next);
    invoke("autostart_set", { enabled: next }).catch(() => setAuto(!next));
  };

  return (
    <div className="st-page">
      <header className="st-header">
        <button className="st-back" onClick={onBack} aria-label="Back">
          <ArrowLeft size={16} />
        </button>
        <strong>Settings</strong>
        <button
          className="st-quit"
          onClick={() => invoke("quit_app")}
          title="Quit Belovyn (restores Windows popups)"
        >
          <Power size={12} />
          Quit
        </button>
      </header>

      <div className="st-list">
        <span className="st-section">General</span>
        <Row label="Launch at startup" hint="Start Belovyn when Windows starts">
          <Switch on={auto} onClick={toggleAuto} label="Launch at startup" />
        </Row>
        <Row label="Time format">
          <Seg
            value={hour12}
            options={[
              { label: "24h", value: false },
              { label: "12h", value: true },
            ]}
            onChange={(v) => setSetting("hour12", v)}
          />
        </Row>
        <Row label="Week starts on">
          <Seg
            value={weekStart}
            options={[
              { label: "Mon", value: 1 },
              { label: "Sun", value: 0 },
            ]}
            onChange={(v) => setSetting("weekStart", v)}
          />
        </Row>

        <span className="st-section">Island</span>
        <Row label="Hide in fullscreen apps" hint="Games and fullscreen video">
          <Switch
            on={fullscreenHide}
            onClick={() => setSetting("fullscreenHide", !fullscreenHide)}
            label="Hide in fullscreen apps"
          />
        </Row>
        <Row label="Hover delay" hint="How long to hover before it expands">
          <Seg
            value={hoverMs}
            options={[
              { label: "Instant", value: 0 },
              { label: "Normal", value: 150 },
              { label: "Slow", value: 400 },
            ]}
            onChange={(v) => setSetting("hoverMs", v)}
          />
        </Row>
        <Row label="Top offset" hint="Gap from the top of the screen">
          <Seg
            value={topOffset}
            options={[
              { label: "Flush", value: 0 },
              { label: "Normal", value: 10 },
              { label: "Low", value: 24 },
            ]}
            onChange={(v) => setSetting("topOffset", v)}
          />
        </Row>
        {screens > 1 && (
          <Row label="Screen">
            <Seg
              value={monitor}
              options={[
                { label: "Primary", value: 0 },
                ...Array.from({ length: screens }, (_, i) => ({
                  label: String(i + 1),
                  value: i + 1,
                })),
              ]}
              onChange={(v) => setSetting("monitor", v)}
            />
          </Row>
        )}

        <span className="st-section">Appearance</span>
        <Row label="Eyes" hint="Calm keeps them still until music plays">
          <Seg
            value={eyes}
            options={[
              { label: "Lively", value: "lively" },
              { label: "Calm", value: "calm" },
              { label: "Still", value: "still" },
            ]}
            onChange={(v) => setSetting("eyes", v)}
          />
        </Row>
        <Row label="Glow" hint="Gradient in the collapsed island">
          <Switch
            on={glow}
            onClick={() => setSetting("glow", !glow)}
            label="Glow"
          />
        </Row>
        <Row label="Animations" hint="Auto follows Windows">
          <Seg
            value={motion}
            options={[
              { label: "Auto", value: "auto" },
              { label: "Off", value: "off" },
            ]}
            onChange={(v) => setSetting("motion", v)}
          />
        </Row>
        <Row label="Lyrics in the notch" hint="Song line next to the eyes">
          <Switch
            on={lyrics}
            onClick={() => setSetting("lyrics", !lyrics)}
            label="Lyrics in the notch"
          />
        </Row>

        <span className="st-section">Notifications</span>
        <Row label="Hide Windows popups" hint="Only show them in the island">
          <Switch
            on={native}
            onClick={toggleNative}
            label="Hide Windows popups"
          />
        </Row>
        <Row label="Hide previews" hint="Show only the app name in the notch">
          <Switch
            on={hidePreview}
            onClick={togglePrivacy}
            label="Hide previews"
          />
        </Row>
        <Row label="Alert duration">
          <Seg
            value={alertMs}
            options={[
              { label: "3s", value: 3000 },
              { label: "4s", value: 4000 },
              { label: "6s", value: 6000 },
            ]}
            onChange={(v) => setSetting("alertMs", v)}
          />
        </Row>
        <Row label="Muted apps" hint={muted ? `${muted} muted` : "None"}>
          <button className="st-btn" disabled={!muted} onClick={unmuteAll}>
            Unmute all
          </button>
        </Row>
      </div>
    </div>
  );
}

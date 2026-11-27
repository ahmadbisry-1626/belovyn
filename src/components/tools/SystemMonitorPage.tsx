import { memo, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  ArrowLeft,
  Cpu,
  Download,
  HardDrive,
  MemoryStick,
  Network,
  Upload,
} from "lucide-react";

interface DiskStats {
  name: string;
  mount_point: string;
  used_space: number;
  total_space: number;
  usage: number;
}

interface SystemStats {
  cpu_usage: number;
  used_memory: number;
  total_memory: number;
  memory_usage: number;
  download_speed: number;
  upload_speed: number;
  disks: DiskStats[];
}

type History = { cpu: number[]; down: number[]; up: number[] };

const HISTORY = 30;
const EMPTY: History = { cpu: [], down: [], up: [] };

const push = (arr: number[], v: number) => [...arr.slice(-(HISTORY - 1)), v];
const tone = (v: number) => (v >= 90 ? "hot" : v >= 75 ? "warm" : "");
const gb = (bytes: number) => (bytes / 1024 ** 3).toFixed(1);
const sizeParts = (bytes: number, gbDigits = 1): [string, string] =>
  bytes >= 1024 ** 4
    ? [(bytes / 1024 ** 4).toFixed(1), "TB"]
    : [(bytes / 1024 ** 3).toFixed(gbDigits), "GB"];

const size = (bytes: number, gbDigits = 1) =>
  sizeParts(bytes, gbDigits).join(" ");

function formatSpeed(bytes: number) {
  if (bytes < 1024) return `${bytes.toFixed(0)} B/s`;
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KB/s`;
  return `${(bytes / 1024 ** 2).toFixed(1)} MB/s`;
}

/* ---------- ring gauge ---------- */
const R = 29;
const C = 2 * Math.PI * R;

const Ring = memo(function Ring({
  value,
  label,
}: {
  value: number;
  label: string;
}) {
  return (
    <div className="sys-ring">
      <svg viewBox="0 0 70 70">
        <circle className="sys-ring-track" cx="35" cy="35" r={R} />
        <circle
          className="sys-ring-fill"
          cx="35"
          cy="35"
          r={R}
          strokeDasharray={C}
          strokeDashoffset={C * (1 - Math.min(value, 100) / 100)}
        />
      </svg>
      <span>{label}</span>
    </div>
  );
});

/* ---------- sparkline ---------- */
const W = 100;
const H = 30;

const Sparkline = memo(function Sparkline({
  data,
  max,
  minPeak = 1,
}: {
  data: number[];
  max?: number;
  minPeak?: number;
}) {
  if (data.length < 2) {
    return (
      <svg className="spark" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" />
    );
  }

  const peak = max ?? Math.max(minPeak, ...data);
  const step = W / (HISTORY - 1);
  const firstX = W - (data.length - 1) * step;

  const points = data.map((v, i) => {
    const x = firstX + i * step;
    const y = H - 2 - (Math.min(v, peak) / peak) * (H - 4);
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });

  const line = `M${points.join(" L")}`;
  const area = `${line} L${W},${H} L${firstX.toFixed(1)},${H} Z`;

  return (
    <svg className="spark" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none">
      <path className="spark-area" d={area} />
      <path className="spark-line" d={line} />
    </svg>
  );
});

/* ---------- page ---------- */
export default function SystemMonitorPage({ onBack }: { onBack: () => void }) {
  const [stats, setStats] = useState<SystemStats | null>(null);
  const [history, setHistory] = useState<History>(EMPTY);
  const [error, setError] = useState<string | null>(null);
  const [active, setActive] = useState(true);
  const [driveId, setDriveId] = useState<string | null>(null);
  const skipNext = useRef(false);

  // only poll while the island is expanded
  useEffect(() => {
    const subs = Promise.all([
      listen("island-enter", () => setActive(true)),
      listen("island-leave", () => setActive(false)),
    ]);

    return () => {
      subs.then((fns) => fns.forEach((fn) => fn()));
    };
  }, []);

  useEffect(() => {
    if (!active) return;

    let mounted = true;
    let timeoutId: ReturnType<typeof setTimeout>;

    const tick = async () => {
      try {
        const result = await invoke<SystemStats>("get_system_stats");
        if (!mounted) return;

        // first sample after a pause covers the whole gap, so ignore it
        if (skipNext.current) {
          skipNext.current = false;
        } else {
          setStats(result);
          setHistory((h) => ({
            cpu: push(h.cpu, result.cpu_usage),
            down: push(h.down, result.download_speed),
            up: push(h.up, result.upload_speed),
          }));
          setError(null);
        }
      } catch (err) {
        if (mounted) setError(String(err));
      }

      if (mounted) timeoutId = setTimeout(tick, 1000);
    };

    tick();

    return () => {
      mounted = false;
      skipNext.current = true;
      clearTimeout(timeoutId);
    };
  }, [active]);

  const cpu = stats?.cpu_usage ?? 0;
  const memory = stats?.memory_usage ?? 0;
  const disks = stats?.disks ?? [];
  const drive = disks.find((d) => d.mount_point === driveId) ?? disks[0];
  const free = drive ? drive.total_space - drive.used_space : 0;
  const [freeValue, freeUnit] = sizeParts(free);

  return (
    <div className="sys-page">
      <header className="sys-header">
        <button className="sys-back" onClick={onBack}>
          <ArrowLeft size={16} />
        </button>

        <div className="sys-title">
          <Activity size={16} />
          <strong>System Monitor</strong>
        </div>

        <span className="sys-live">
          <span />
          Live
        </span>
      </header>

      {error ? (
        <div className="sys-error">Unable to read system stats</div>
      ) : (
        <div className="sys-grid">
          {/* CPU */}
          <section className={`sys-card cpu ${tone(cpu)}`}>
            <Ring value={cpu} label={stats ? `${cpu.toFixed(0)}%` : "--"} />

            <div className="sys-body">
              <div className="sys-label">
                <Cpu size={13} />
                CPU
              </div>
              <div className="sys-spark-box">
                <Sparkline data={history.cpu} max={100} />
              </div>
              <span className="sys-caption">Last 30 seconds</span>
            </div>
          </section>

          {/* Memory */}
          <section className={`sys-card mem ${tone(memory)}`}>
            <Ring value={memory} label={stats ? `${memory.toFixed(0)}%` : "--"} />

            <div className="sys-body center">
              <div className="sys-label">
                <MemoryStick size={13} />
                Memory
              </div>
              <strong className="sys-big">
                {stats ? gb(stats.used_memory) : "--"}
                <small> GB</small>
              </strong>
              <span className="sys-caption">
                {stats ? `of ${gb(stats.total_memory)} GB` : "Reading..."}
              </span>
            </div>
          </section>

          {/* Network */}
          <section className="sys-card column">
            <div className="sys-label">
              <Network size={13} />
              Network
            </div>

            <div className="sys-net-row down">
              <Download size={13} />
              <strong>{stats ? formatSpeed(stats.download_speed) : "--"}</strong>
              <div className="sys-net-spark">
                <Sparkline data={history.down} minPeak={102400} />
              </div>
            </div>

            <div className="sys-net-row up">
              <Upload size={13} />
              <strong>{stats ? formatSpeed(stats.upload_speed) : "--"}</strong>
              <div className="sys-net-spark">
                <Sparkline data={history.up} minPeak={102400} />
              </div>
            </div>
          </section>

          {/* Storage */}
          {/* Storage */}
          <section
            className={`sys-card storage ${drive ? tone(drive.usage) : ""}`}
          >
            <Ring
              value={drive?.usage ?? 0}
              label={drive ? `${drive.usage.toFixed(0)}%` : "--"}
            />

            <div className="sys-body center">
              <div className="sys-label">
                <HardDrive size={13} />
                Storage
                {disks.length > 1 && (
                  <span className="sys-chips">
                    {disks.slice(0, 4).map((d) => (
                      <button
                        key={d.mount_point}
                        type="button"
                        className={`sys-chip ${
                          d.mount_point === drive?.mount_point ? "on" : ""
                        } ${tone(d.usage)}`}
                        onClick={() => setDriveId(d.mount_point)}
                      >
                        {d.name.replace(":", "")}
                      </button>
                    ))}
                    {disks.length > 4 && (
                      <span className="sys-more">+{disks.length - 4}</span>
                    )}
                  </span>
                )}
              </div>

              {drive ? (
                <>
                  <strong className="sys-big">
                    {freeValue}
                    <small> {freeUnit} free</small>
                  </strong>
                  <span className="sys-caption">
                    of {size(drive.total_space, 0)} · {drive.name}
                  </span>
                </>
              ) : (
                <span className="sys-caption">
                  {stats ? "No drives detected" : "Reading drives..."}
                </span>
              )}
            </div>
          </section>
        </div>
      )}
    </div>
  );
}

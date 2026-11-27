import { useEffect, useState, useCallback, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  Calculator,
  ClipboardList,
  Pipette,
  NotebookPen,
  LineSquiggle,
  Clock,
} from "lucide-react";
import ClipboardHistoryPage from "./ClipboardHistoryPage";
import { get, set } from "idb-keyval";
import { writeImage } from "@tauri-apps/plugin-clipboard-manager";
import { readClipboardImage } from "./clipboardImage";
import CalculatorPage from "./CalculatorPage";
import { invoke } from "@tauri-apps/api/core";
import QuickNotesPage from "./QuickNotesPage";
import TimerPage from "./TimerPage";
import SystemMonitorPage from "./SystemMonitorPage";

export type ClipboardItem = {
  id: string;
  text: string; // "" for images
  image?: Blob;
  thumb?: Blob;
  createdAt: number;
};

const STORAGE_KEY = "belovyn-clipboard-history";
const MAX_ITEMS = 50;

const miniTools = [
  { id: "calculator", label: "Calculator", icon: Calculator },
  { id: "color-picker", label: "Screen Eyedropper", icon: Pipette },
  { id: "draw", label: "Draw on Screen", icon: LineSquiggle },
  { id: "notes", label: "Quick Notes", icon: NotebookPen },
];

function getSavedHistory(): ClipboardItem[] {
  try {
    return JSON.parse(localStorage.getItem(STORAGE_KEY) || "[]");
  } catch {
    return [];
  }
}

type Props = {
  onPageChange: (page: string | null) => void;
};

type QuickStats = { cpu: number; mem: number };

const tone = (v: number) => (v >= 90 ? "hot" : v >= 75 ? "warm" : "");

// polls only while the dashboard is visible and the island is expanded
function useQuickStats(enabled: boolean) {
  const [stats, setStats] = useState<QuickStats | null>(null);
  const [expanded, setExpanded] = useState(true);

  useEffect(() => {
    const subs = Promise.all([
      listen("island-enter", () => setExpanded(true)),
      listen("island-leave", () => setExpanded(false)),
    ]);

    return () => {
      subs.then((fns) => fns.forEach((fn) => fn()));
    };
  }, []);

  useEffect(() => {
    if (!enabled || !expanded) return;

    let mounted = true;
    let timeoutId: ReturnType<typeof setTimeout>;

    const tick = async () => {
      try {
        const r = await invoke<{
          cpu_usage: number;
          memory_usage: number;
        }>("get_system_stats");

        if (mounted) {
          setStats({
            cpu: Math.round(r.cpu_usage),
            mem: Math.round(r.memory_usage),
          });
        }
      } catch {
        /* keep last value */
      }

      if (mounted) timeoutId = setTimeout(tick, 2000);
    };

    tick();

    return () => {
      mounted = false;
      clearTimeout(timeoutId);
    };
  }, [enabled, expanded]);

  return stats;
}

export default function ToolsDashboard({ onPageChange }: Props) {
  const [clipboardItems, setClipboardItems] = useState<ClipboardItem[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [activeView, setActiveView] = useState<
    "tools" | "clipboard" | "calculator" | "notes" | "timer" | "system"
  >("tools");
  const ignoreUntil = useRef(0);
  const quick = useQuickStats(activeView === "tools");
  const latest = clipboardItems[0];
  const latestLabel = latest
    ? latest.thumb
      ? "Screenshot"
      : latest.text.trim().slice(0, 60)
    : "Nothing copied yet";

  const handleOpenTimer = () => {
    onPageChange("timer");
    setActiveView("timer");
  };

  const handleOpenNotes = () => {
    onPageChange("notes");
    setActiveView("notes");
  };

  const handleOpenCalculator = () => {
    onPageChange("calculator");
    setActiveView("calculator");
  };

  const handleOpenClipboard = () => {
    onPageChange("clipboard");
    setActiveView("clipboard");
  };

  const handleOpenSystem = () => {
    onPageChange("system");
    setActiveView("system");
  };

  const handleBack = () => {
    onPageChange(null);
    setActiveView("tools");
  };

  // Load (falls back to old localStorage history once)
  useEffect(() => {
    get<ClipboardItem[]>(STORAGE_KEY).then((saved) => {
      setClipboardItems(saved ?? getSavedHistory());
      setLoaded(true);
    });
  }, []);

  // Save, debounced
  useEffect(() => {
    if (!loaded) return;
    const id = setTimeout(() => set(STORAGE_KEY, clipboardItems), 500);
    return () => clearTimeout(id);
  }, [clipboardItems, loaded]);

  // Listen
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;

    listen<string>("clipboard-updated", async (event) => {
      if (Date.now() < ignoreUntil.current) return;

      const text = event.payload.trim();

      if (text) {
        setClipboardItems((current) => {
          if (current[0]?.text === text) return current;
          const remaining = current.filter((i) => i.text !== text);
          return [
            { id: crypto.randomUUID(), text, createdAt: Date.now() },
            ...remaining,
          ].slice(0, MAX_ITEMS);
        });
        return;
      }

      const img = await readClipboardImage();
      if (!img) return;

      setClipboardItems((current) => {
        const remaining = current.filter(
          (i) => i.image?.size !== img.image.size,
        );
        return [
          {
            id: crypto.randomUUID(),
            text: "",
            image: img.image,
            thumb: img.thumb,
            createdAt: Date.now(),
          },
          ...remaining,
        ].slice(0, MAX_ITEMS);
      });
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const handleCopy = useCallback(async (item: ClipboardItem) => {
    // ignore the clipboard event caused by our own write
    ignoreUntil.current = Date.now() + 800;

    // move to top, keep the same id, no new item
    setClipboardItems((items) => {
      const index = items.findIndex((i) => i.id === item.id);
      if (index <= 0) return items; // missing or already first
      return [
        items[index],
        ...items.slice(0, index),
        ...items.slice(index + 1),
      ];
    });

    try {
      if (item.image) {
        await writeImage(new Uint8Array(await item.image.arrayBuffer()));
      } else {
        await navigator.clipboard.writeText(item.text);
      }
    } catch (error) {
      console.error("Failed to copy clipboard item:", error);
      ignoreUntil.current = 0;
    }
  }, []);

  const handleDelete = useCallback((id: string) => {
    setClipboardItems((items) => items.filter((i) => i.id !== id));
  }, []);

  const handleClear = useCallback(() => setClipboardItems([]), []);

  const handleToolClick = async (toolId: string) => {
    if (toolId === "calculator") {
      handleOpenCalculator();
      return;
    }

    if (toolId === "notes") {
      handleOpenNotes();
      return;
    }

    if (toolId === "draw") {
      try {
        await invoke("start_draw_overlay");
      } catch (error) {
        console.error("Failed to start drawing mode:", error);
      }
    }

    if (toolId === "color-picker") {
      try {
        await invoke("start_eyedropper");
      } catch (error) {
        console.error("Failed to start eyedropper:", error);
      }
    }
  };

  return (
    <div className="tools-dashboard">
      {/* Main tools dashboard */}
      <div
        style={{
          display: activeView === "tools" ? "block" : "none",
        }}
      >
        <div className="tools-grid">
          {/* System */}
          <button
            type="button"
            className={`tool-card sys ${quick ? tone(Math.max(quick.cpu, quick.mem)) : ""}`}
            onClick={handleOpenSystem}
          >
            <span className="tool-top">
              <Activity size={18} />
              <span className="tool-pill live">
                <i />
                Live
              </span>
            </span>

            <span className="tool-body">
              <strong className="tool-value">
                {quick ? `${quick.cpu}%` : "--"}
                <small>CPU</small>
              </strong>
              <span className="tool-bar">
                <span
                  style={{ transform: `scaleX(${(quick?.cpu ?? 0) / 100})` }}
                />
              </span>
              <span className="tool-caption">
                {quick ? `RAM ${quick.mem}% used` : "System Monitor"}
              </span>
            </span>
          </button>

          {/* Clipboard */}
          <button
            type="button"
            className="tool-card clip"
            onClick={handleOpenClipboard}
          >
            <span className="tool-top">
              <ClipboardList size={18} />
              <span className="tool-pill">{clipboardItems.length}</span>
            </span>

            <span className="tool-body">
              <strong className="tool-title">Clipboard</strong>
              <span className="tool-preview">{latestLabel}</span>
              <span className="tool-caption">
                {clipboardItems.length} saved{" "}
                {clipboardItems.length === 1 ? "item" : "items"}
              </span>
            </span>
          </button>

          {/* Timer */}
          <button
            type="button"
            className="tool-card time"
            onClick={handleOpenTimer}
          >
            <span className="tool-top">
              <Clock size={18} />
              <span className="tool-pill">Focus</span>
            </span>

            <span className="tool-body">
              <strong className="tool-title">Timer</strong>
              <span className="tool-preview">Countdown and stopwatch</span>
              <span className="tool-caption">Track your time</span>
            </span>
          </button>

          {/* Mini tools */}
          {miniTools.map((tool) => {
            const Icon = tool.icon;

            return (
              <button
                key={tool.id}
                type="button"
                className="mini-tool"
                title={tool.label}
                onClick={() => handleToolClick(tool.id)}
              >
                <Icon size={20} strokeWidth={1.8} />
              </button>
            );
          })}
        </div>
      </div>

      {/* Timer stays mounted when navigating away */}
      <div
        className="timer-page-host"
        style={{
          display: activeView === "timer" ? "flex" : "none",
        }}
      >
        <TimerPage onBack={handleBack} />
      </div>

      {/* Other tool pages */}
      {activeView === "system" && <SystemMonitorPage onBack={handleBack} />}

      {activeView === "calculator" && <CalculatorPage onBack={handleBack} />}

      {activeView === "notes" && <QuickNotesPage onBack={handleBack} />}

      {activeView === "clipboard" && (
        <ClipboardHistoryPage
          items={clipboardItems}
          onBack={handleBack}
          onCopy={handleCopy}
          onDelete={handleDelete}
          onClear={handleClear}
        />
      )}
    </div>
  );
}

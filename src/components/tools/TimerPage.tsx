import { useEffect, useState } from "react";
import {
  ArrowLeft,
  Flag,
  Pause,
  Play,
  RotateCcw,
  Timer,
  Watch,
} from "lucide-react";
import { armTimer, disarmTimer } from "./timerAlert";

type Props = {
  onBack: () => void;
};

type Mode = "timer" | "stopwatch";

const PRESETS = [5, 10, 25, 45];

const R = 54;
const C = 2 * Math.PI * R;

function formatTime(ms: number, showCentiseconds = false) {
  const total = Math.max(0, ms);
  const centiseconds = Math.floor((total % 1000) / 10);
  const totalSeconds = Math.floor(total / 1000);
  const seconds = totalSeconds % 60;
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const hours = Math.floor(totalSeconds / 3600);

  const pad = (value: number) => String(value).padStart(2, "0");

  const time =
    hours > 0
      ? `${pad(hours)}:${pad(minutes)}:${pad(seconds)}`
      : `${pad(Math.floor(totalSeconds / 60))}:${pad(seconds)}`;

  return showCentiseconds ? `${time}.${pad(centiseconds)}` : time;
}

function span(ms: number) {
  const s = Math.round(ms / 1000);
  const m = Math.floor(s / 60);
  const r = s % 60;
  return m && r ? `${m}m ${r}s` : m ? `${m} min` : `${r} sec`;
}

export default function TimerPage({ onBack }: Props) {
  const [mode, setMode] = useState<Mode>("timer");

  // Timer state
  const [timerMinutes, setTimerMinutes] = useState(25);
  const [timerSeconds, setTimerSeconds] = useState(0);
  const [timerRemaining, setTimerRemaining] = useState(25 * 60 * 1000);
  const [timerEndAt, setTimerEndAt] = useState<number | null>(null);
  const [timerRunning, setTimerRunning] = useState(false);
  const [timerFinished, setTimerFinished] = useState(false);

  // Stopwatch state
  const [elapsed, setElapsed] = useState(0);
  const [stopwatchStartedAt, setStopwatchStartedAt] = useState<number | null>(
    null,
  );
  const [stopwatchRunning, setStopwatchRunning] = useState(false);
  const [laps, setLaps] = useState<number[]>([]);

  const selectedDuration = (timerMinutes * 60 + timerSeconds) * 1000;

  useEffect(() => {
    if (!timerRunning || timerEndAt === null) return;

    const update = () => {
      const remaining = Math.max(0, timerEndAt - Date.now());
      setTimerRemaining(remaining);

      if (remaining <= 0) {
        setTimerRunning(false);
        setTimerEndAt(null);
        setTimerFinished(true);
      }
    };

    update();
    const interval = window.setInterval(update, 100);

    return () => window.clearInterval(interval);
  }, [timerRunning, timerEndAt]);

  useEffect(() => {
    if (!stopwatchRunning || stopwatchStartedAt === null) return;

    const update = () => {
      setElapsed(performance.now() - stopwatchStartedAt);
    };

    update();
    const interval = window.setInterval(update, 40);

    return () => window.clearInterval(interval);
  }, [stopwatchRunning, stopwatchStartedAt]);

  const updateDuration = (minutes: number, seconds: number) => {
    const safeMinutes = Math.min(999, Math.max(0, minutes));
    const safeSeconds = Math.min(59, Math.max(0, seconds));

    setTimerMinutes(safeMinutes);
    setTimerSeconds(safeSeconds);

    setTimerRemaining((safeMinutes * 60 + safeSeconds) * 1000);
    setTimerFinished(false);
  };

  const selectPreset = (minutes: number) => {
    disarmTimer()
    setTimerRunning(false);
    setTimerEndAt(null);
    updateDuration(minutes, 0);
  };

  const startTimer = () => {
    const remaining = timerRemaining > 0 ? timerRemaining : selectedDuration;
    if (remaining <= 0) return;

    const endAt = Date.now() + remaining;
    setTimerRemaining(remaining);
    setTimerEndAt(endAt);
    setTimerFinished(false);
    setTimerRunning(true);
    armTimer(endAt, `${span(selectedDuration)} timer finished`);
  };

  const pauseTimer = () => {
    disarmTimer()
    if (timerEndAt !== null) {
      setTimerRemaining(Math.max(0, timerEndAt - Date.now()));
    }

    setTimerRunning(false);
    setTimerEndAt(null);
  };

  const resetTimer = () => {
    disarmTimer()
    setTimerRunning(false);
    setTimerEndAt(null);
    setTimerRemaining(selectedDuration);
    setTimerFinished(false);
  };

  const startStopwatch = () => {
    setStopwatchStartedAt(performance.now() - elapsed);
    setStopwatchRunning(true);
  };

  const pauseStopwatch = () => {
    if (stopwatchStartedAt !== null) {
      setElapsed(performance.now() - stopwatchStartedAt);
    }

    setStopwatchRunning(false);
    setStopwatchStartedAt(null);
  };

  const resetStopwatch = () => {
    setStopwatchRunning(false);
    setStopwatchStartedAt(null);
    setElapsed(0);
    setLaps([]);
  };

  const recordLap = () => {
    const current =
      stopwatchRunning && stopwatchStartedAt !== null
        ? performance.now() - stopwatchStartedAt
        : elapsed;

    setLaps((list) => [current, ...list]);
  };

  const isTimer = mode === "timer";
  const isRunning = isTimer ? timerRunning : stopwatchRunning;
  const finished = isTimer && timerFinished;

  const displayTime = isTimer
    ? formatTime(timerRemaining)
    : formatTime(elapsed, true);

  // ring progress: timer drains, stopwatch sweeps once per minute
  const progress = isTimer
    ? selectedDuration > 0
      ? Math.min(1, timerRemaining / selectedDuration)
      : 0
    : (elapsed % 60000) / 60000;

  const status = finished ? "Time's up" : isRunning ? "Running" : "Ready";

  const toggle = isTimer
    ? timerRunning
      ? pauseTimer
      : startTimer
    : stopwatchRunning
      ? pauseStopwatch
      : startStopwatch;

  return (
    <div className="tm-page">
      <header className="tm-header">
        <button className="tm-back" onClick={onBack} aria-label="Back">
          <ArrowLeft size={16} />
        </button>

        <div className="tm-title">
          {isTimer ? <Timer size={16} /> : <Watch size={16} />}
          <strong>{isTimer ? "Timer" : "Stopwatch"}</strong>
        </div>

        <div className="tm-switch">
          <button
            className={isTimer ? "active" : ""}
            onClick={() => setMode("timer")}
          >
            Timer
          </button>
          <button
            className={!isTimer ? "active" : ""}
            onClick={() => setMode("stopwatch")}
          >
            Stopwatch
          </button>
        </div>
      </header>

      <div className="tm-body">
        {/* ring */}
        <div
          className={`tm-ring ${isTimer ? "timer" : "stopwatch"} ${
            finished ? "finished" : ""
          }`}
        >
          <svg viewBox="0 0 120 120">
            <circle className="tm-ring-track" cx="60" cy="60" r={R} />
            <circle
              className="tm-ring-fill"
              cx="60"
              cy="60"
              r={R}
              strokeDasharray={C}
              strokeDashoffset={C * (1 - progress)}
            />
          </svg>

          <div className="tm-ring-center">
            <span className="tm-time">{displayTime}</span>
            <span className="tm-status">{status}</span>
          </div>
        </div>

        {/* controls */}
        <div className="tm-side">
          {isTimer ? (
            <div className="tm-set">
              <div className="tm-inputs">
                <label>
                  <input
                    type="number"
                    min="0"
                    max="999"
                    value={timerMinutes}
                    disabled={timerRunning}
                    onChange={(e) =>
                      updateDuration(Number(e.target.value) || 0, timerSeconds)
                    }
                  />
                  <span>min</span>
                </label>

                <b>:</b>

                <label>
                  <input
                    type="number"
                    min="0"
                    max="59"
                    value={timerSeconds}
                    disabled={timerRunning}
                    onChange={(e) =>
                      updateDuration(timerMinutes, Number(e.target.value) || 0)
                    }
                  />
                  <span>sec</span>
                </label>
              </div>

              <div className="tm-presets">
                {PRESETS.map((m) => (
                  <button
                    key={m}
                    className={
                      timerMinutes === m && timerSeconds === 0 ? "active" : ""
                    }
                    disabled={timerRunning}
                    onClick={() => selectPreset(m)}
                  >
                    {m}m
                  </button>
                ))}
              </div>
            </div>
          ) : (
            <div className="tm-laps">
              {laps.length === 0 ? (
                <div className="tm-laps-empty">
                  <Flag size={14} />
                  <span>No laps yet</span>
                </div>
              ) : (
                laps.slice(0, 3).map((lap, i) => (
                  <div className="tm-lap" key={laps.length - i}>
                    <span>Lap {laps.length - i}</span>
                    <strong>{formatTime(lap, true)}</strong>
                  </div>
                ))
              )}
            </div>
          )}

          <div className="tm-actions">
            <button
              className="tm-icon-btn"
              onClick={isTimer ? resetTimer : resetStopwatch}
              aria-label="Reset"
            >
              <RotateCcw size={16} />
            </button>

            {!isTimer && (
              <button
                className="tm-icon-btn"
                onClick={recordLap}
                disabled={!stopwatchRunning}
                aria-label="Lap"
              >
                <Flag size={16} />
              </button>
            )}

            <button
              className="tm-primary"
              onClick={toggle}
              disabled={
                isTimer &&
                !timerRunning &&
                selectedDuration <= 0 &&
                timerRemaining <= 0
              }
            >
              {isRunning ? <Pause size={16} /> : <Play size={16} />}
              {isRunning ? "Pause" : finished ? "Again" : "Start"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

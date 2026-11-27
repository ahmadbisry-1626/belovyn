import { memo, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Music, Pause, Play, SkipBack, SkipForward } from "lucide-react";
import { useMedia } from "./useMedia";
import LyricsView from "./LyricsView";
import VolumeControl from "./VolumeControl";

const fmt = (ms: number) => {
  const s = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
};

function MediaPage({ expanded }: { expanded: boolean }) {
  const info = useMedia((s) => s.info);
  const art = useMedia((s) => s.art);
  const color = useMedia((s) => s.color);

  const [now, setNow] = useState(() => performance.now());
  const [drag, setDrag] = useState<number | null>(null); // 0..1 while seeking
  const dragging = useRef(false);
  const releaseTimer = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  );

  const lyrics = useMedia((s) => s.lyrics);
  const loading = useMedia((s) => s.lyricsLoading);

  const playing = !!info?.playing;
  const syncedAt = info?.syncedAt;

  // tick once per second, only while it matters
  useEffect(() => {
    if (!expanded || !playing) return;
    setNow(performance.now());
    const id = setInterval(() => setNow(performance.now()), 1000);
    return () => clearInterval(id);
  }, [expanded, playing, syncedAt]);

  useEffect(() => () => clearTimeout(releaseTimer.current), []);

  if (!info) {
    return (
      <div className="media-empty">
        <div className="media-empty-icon">
          <Music size={20} />
        </div>
        <strong>Nothing playing</strong>
        <span>Play something in Spotify or any player</span>
      </div>
    );
  }

  const canSeek = info.durationMs > 0;
  const elapsed = playing ? Math.max(0, now - info.syncedAt) : 0;
  const position = Math.min(
    info.positionMs + elapsed,
    info.durationMs || Infinity,
  );
  const progress = canSeek ? position / info.durationMs : 0;

  const shown = drag ?? progress;
  const shownMs = drag !== null ? drag * info.durationMs : position;

  const fracAt = (e: React.PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
  };

  const onDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!canSeek) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    clearTimeout(releaseTimer.current);
    dragging.current = true;
    setDrag(fracAt(e));
  };

  const onMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (dragging.current) setDrag(fracAt(e));
  };

  const onUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging.current) return;
    dragging.current = false;
    const f = fracAt(e);
    setDrag(f);
    invoke("media_seek", { positionMs: Math.round(f * info.durationMs) });
    // hold the value briefly so the bar doesn't snap back before Windows updates
    releaseTimer.current = setTimeout(() => setDrag(null), 600);
  };

  const paused = playing ? "" : " paused";

  return (
    <div
      className="media-page"
      style={{ "--mc": color } as React.CSSProperties}
    >
      <div className="media-left">
        <div className="media-head">
          {art ? (
            <img
              key={art}
              className={`media-art${paused}`}
              src={art}
              alt=""
              draggable={false}
            />
          ) : (
            <div key="none" className={`media-art media-art-empty${paused}`}>
              <Music size={26} />
            </div>
          )}

          <div className="media-meta" key={`${info.title}\u0001${info.artist}`}>
            <strong className="media-title">{info.title}</strong>
            <span className="media-artist">{info.artist || info.album}</span>
          </div>
        </div>

        <div className="media-progress">
          <div
            className="media-bar-hit"
            onPointerDown={onDown}
            onPointerMove={onMove}
            onPointerUp={onUp}
          >
            <div className="media-bar">
              <span
                style={{
                  transform: `scaleX(${shown})`,
                  transition: drag !== null ? "none" : undefined,
                }}
              />
            </div>
          </div>
          <div className="media-times">
            <span>{fmt(shownMs)}</span>
            <span>{canSeek ? fmt(info.durationMs) : "--:--"}</span>
          </div>
        </div>

        <div className="media-controls">
          <div className="media-buttons">
            <button
              type="button"
              className="media-btn"
              onClick={() => invoke("media_prev")}
            >
              <SkipBack size={16} fill="currentColor" />
            </button>
            <button
              type="button"
              className="media-btn main"
              onClick={() => invoke("media_toggle")}
            >
              {playing ? (
                <Pause size={17} fill="currentColor" />
              ) : (
                <Play size={17} fill="currentColor" />
              )}
            </button>
            <button
              type="button"
              className="media-btn"
              onClick={() => invoke("media_next")}
            >
              <SkipForward size={16} fill="currentColor" />
            </button>
          </div>

          <VolumeControl expanded={expanded} />
        </div>
      </div>

      <div className="lyrics-slot">
        {lyrics ? (
          <LyricsView lyrics={lyrics} info={info} expanded={expanded} />
        ) : (
          <span className="lyrics-note">
            {loading ? "Searching lyrics…" : "No synced lyrics"}
          </span>
        )}
      </div>
    </div>
  );
}

export default memo(MediaPage);

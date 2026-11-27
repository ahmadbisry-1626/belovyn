import { useEffect, useState } from "react";
import { useMedia } from "./useMedia";
import { LEAD_MS, indexAt } from "./lyrics";

/** Text of the line being sung right now. Sleeps until the next line is due, no polling. */
export function useLyricLine(enabled: boolean): string | null {
  const lyrics = useMedia((s) => s.lyrics);
  const info = useMedia((s) => s.info);
  const [line, setLine] = useState<string | null>(null);

  useEffect(() => {
    if (!enabled || !lyrics || !info) {
      setLine(null);
      return;
    }

    let timer: ReturnType<typeof setTimeout> | undefined;

    const tick = () => {
      const pos =
        info.positionMs +
        (info.playing ? performance.now() - info.syncedAt : 0) +
        LEAD_MS;
      const i = indexAt(lyrics.times, pos);
      setLine(i >= 0 ? lyrics.texts[i] : "♪");

      if (info.playing && i + 1 < lyrics.times.length) {
        timer = setTimeout(tick, Math.max(40, lyrics.times[i + 1] - pos));
      }
    };

    tick();
    return () => clearTimeout(timer);
  }, [enabled, lyrics, info]);

  return line;
}

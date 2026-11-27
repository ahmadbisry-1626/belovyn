import { memo, useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { MediaState } from "./useMedia";
import { LEAD_MS, indexAt, type Lyrics } from "./lyrics";

// static list: renders once per track, never on line changes
const List = memo(function List({
  lyrics,
  listRef,
}: {
  lyrics: Lyrics;
  listRef: React.RefObject<HTMLUListElement | null>;
}) {
  const onClick = (e: React.MouseEvent) => {
    const t = (e.target as HTMLElement).closest<HTMLElement>("[data-t]")?.dataset.t;
    if (t) invoke("media_seek", { positionMs: Number(t) });
  };

  return (
    <ul className="lyrics-list" ref={listRef} onClick={onClick}>
      {lyrics.texts.map((text, i) => (
        <li key={i} data-t={lyrics.times[i]}>
          {text}
        </li>
      ))}
    </ul>
  );
});

type Props = { lyrics: Lyrics; info: MediaState; expanded: boolean };

function LyricsView({ lyrics, info, expanded }: Props) {
  const boxRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const active = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const box = boxRef.current;
    const list = listRef.current;
    if (!box || !list) return;

    let timer: ReturnType<typeof setTimeout> | undefined;
    let current = -1;

    // direct DOM update: one class swap + one transform
    const show = (i: number) => {
      const el = list.children[Math.max(i, 0)] as HTMLElement | undefined;
      if (!el) return;

      if (i !== current || !active.current) {
        active.current?.classList.remove("on");
        if (i >= 0) {
          el.classList.add("on");
          active.current = el;
        } else {
          active.current = null;
        }
        current = i;
      }

      const y = box.clientHeight / 2 - (el.offsetTop + el.offsetHeight / 2);
      list.style.transform = `translateY(${y}px)`;
    };

    // sleep until the next line is due, no interval
    const tick = () => {
      const pos =
        info.positionMs +
        (info.playing ? performance.now() - info.syncedAt : 0) +
        LEAD_MS;
      const i = indexAt(lyrics.times, pos);
      show(i);

      if (info.playing && expanded && i + 1 < lyrics.times.length) {
        timer = setTimeout(tick, Math.max(40, lyrics.times[i + 1] - pos));
      }
    };

    tick();

    // lines re-wrap while the island animates open, so re-center on resize
    const ro = new ResizeObserver(() => show(current));
    ro.observe(box);

    return () => {
      clearTimeout(timer);
      ro.disconnect();
    };
  }, [lyrics, info, expanded]);

  return (
    <div className="lyrics" ref={boxRef}>
      <List lyrics={lyrics} listRef={listRef} />
    </div>
  );
}

export default memo(LyricsView);

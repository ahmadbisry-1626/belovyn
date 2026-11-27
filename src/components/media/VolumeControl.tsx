import { memo, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Volume1, Volume2, VolumeX } from "lucide-react";

function VolumeControl({ expanded }: { expanded: boolean }) {
  const [volume, setVolume] = useState(50);
  const lastSent = useRef(0);

  // read once each time the island opens, no polling
  useEffect(() => {
    if (!expanded) return;
    invoke<number | null>("get_volume")
      .then((v) => {
        if (v !== null) setVolume(v);
      })
      .catch(() => {});
  }, [expanded]);

  const change = (v: number) => {
    setVolume(v);
    const t = performance.now();
    if (t - lastSent.current < 60) return;
    lastSent.current = t;
    invoke("set_volume", { level: v });
  };

  // make sure the final value always lands
  const commit = () => invoke("set_volume", { level: volume });

  const Icon = volume === 0 ? VolumeX : volume < 50 ? Volume1 : Volume2;

  return (
    <div className="media-volume">
      <Icon size={15} />
      <input
        type="range"
        min={0}
        max={100}
        value={volume}
        onChange={(e) => change(Number(e.target.value))}
        onPointerUp={commit}
        onKeyUp={commit}
      />
    </div>
  );
}

export default memo(VolumeControl);

import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import "./EyedropperLoupe.css";

type Frame = { hex: string; pixels: number[] };

const GRID = 11;

export default function EyedropperLoupe() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [hex, setHex] = useState("#000000");

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    const image = new ImageData(GRID, GRID);

    listen<Frame>("eyedropper-frame", ({ payload }) => {
      const ctx = canvasRef.current?.getContext("2d");
      if (!ctx) return;

      payload.pixels.forEach((c, i) => {
        const o = i * 4;
        const off = c === 0xffffffff;
        image.data[o] = off ? 0 : (c >> 16) & 255;
        image.data[o + 1] = off ? 0 : (c >> 8) & 255;
        image.data[o + 2] = off ? 0 : c & 255;
        image.data[o + 3] = off ? 0 : 255;
      });

      ctx.putImageData(image, 0, 0);
      setHex(payload.hex);
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  return (
    <div className="loupe">
      <div className="loupe-lens">
        <canvas ref={canvasRef} width={GRID} height={GRID} />
        <div className="loupe-grid" />
        <div className="loupe-center" />
      </div>

      <div className="loupe-label">
        <span className="loupe-swatch" style={{ background: hex }} />
        {hex}
      </div>
    </div>
  );
}

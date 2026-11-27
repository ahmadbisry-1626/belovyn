import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Eraser, GripVertical, Pencil, Trash2, X } from "lucide-react";

const clamp = (v: number, min: number, max: number) =>
  Math.min(Math.max(v, min), Math.max(min, max));

export default function DrawOverlay() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const ctxRef = useRef<CanvasRenderingContext2D | null>(null);
  const toolbarRef = useRef<HTMLDivElement>(null);

  const last = useRef<{ x: number; y: number } | null>(null);
  const toolbarPos = useRef({ x: 0, y: 0 });
  const dragOffset = useRef<{ x: number; y: number } | null>(null);
  const userMoved = useRef(false);

  const [color, setColor] = useState("#ff4545");
  const [brushSize, setBrushSize] = useState(4);
  const [isEraser, setIsEraser] = useState(false);

  // ---------- toolbar position (no React re-render while dragging) ----------
  const moveToolbar = useCallback((x: number, y: number) => {
    const el = toolbarRef.current;
    if (!el) return;

    const nx = clamp(x, 0, window.innerWidth - el.offsetWidth);
    const ny = clamp(y, 0, window.innerHeight - el.offsetHeight);

    toolbarPos.current = { x: nx, y: ny };
    el.style.transform = `translate(${nx}px, ${ny}px)`;
  }, []);

  // ---------- canvas sizing (fires again when the window becomes visible) ----------
  useEffect(() => {
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;

    ctxRef.current = ctx;

    const resize = () => {
      const dpr = window.devicePixelRatio || 1;
      const w = Math.round(canvas.clientWidth * dpr);
      const h = Math.round(canvas.clientHeight * dpr);

      if (w && h && (canvas.width !== w || canvas.height !== h)) {
        canvas.width = w;
        canvas.height = h;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      }

      const el = toolbarRef.current;
      if (!el) return;

      if (userMoved.current) {
        moveToolbar(toolbarPos.current.x, toolbarPos.current.y);
      } else {
        moveToolbar((window.innerWidth - el.offsetWidth) / 2, 24);
      }
    };

    const observer = new ResizeObserver(resize);
    observer.observe(canvas);
    resize();

    return () => observer.disconnect();
  }, [moveToolbar]);

  const clearCanvas = useCallback(() => {
    const canvas = canvasRef.current;
    const ctx = ctxRef.current;
    if (!canvas || !ctx) return;

    ctx.save();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.restore();
  }, []);

  const exitDrawing = useCallback(() => {
    clearCanvas();
    invoke("stop_draw_overlay").catch(console.error);
  }, [clearCanvas]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        exitDrawing();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [exitDrawing]);

  // ---------- drawing ----------
  const applyBrush = (ctx: CanvasRenderingContext2D) => {
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    ctx.lineWidth = isEraser ? brushSize * 3 : brushSize;
    ctx.strokeStyle = color;
    ctx.globalCompositeOperation = isEraser ? "destination-out" : "source-over";
  };

  const startDrawing = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const ctx = ctxRef.current;
    if (!ctx) return;

    event.currentTarget.setPointerCapture(event.pointerId);
    applyBrush(ctx);

    const { clientX: x, clientY: y } = event;
    last.current = { x, y };

    // dot for a single click
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(x + 0.01, y);
    ctx.stroke();
  };

  const draw = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const ctx = ctxRef.current;
    const from = last.current;
    if (!ctx || !from) return;

    // coalesced events = every mouse sample, not just one per frame
    const events = event.nativeEvent.getCoalescedEvents?.() ?? [];
    const points = events.length ? events : [event.nativeEvent];

    // only the NEW segments are stroked, so cost stays constant
    ctx.beginPath();
    ctx.moveTo(from.x, from.y);

    for (const p of points) {
      ctx.lineTo(p.clientX, p.clientY);
      last.current = { x: p.clientX, y: p.clientY };
    }

    ctx.stroke();
  };

  const stopDrawing = () => {
    last.current = null;
  };

  // ---------- toolbar drag ----------
  const startDrag = (event: React.PointerEvent<HTMLDivElement>) => {
    userMoved.current = true;
    dragOffset.current = {
      x: event.clientX - toolbarPos.current.x,
      y: event.clientY - toolbarPos.current.y,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const onDrag = (event: React.PointerEvent<HTMLDivElement>) => {
    const offset = dragOffset.current;
    if (!offset) return;
    moveToolbar(event.clientX - offset.x, event.clientY - offset.y);
  };

  const endDrag = () => {
    dragOffset.current = null;
  };

  return (
    <main className="draw-overlay">
      <canvas
        ref={canvasRef}
        className="draw-canvas"
        onPointerDown={startDrawing}
        onPointerMove={draw}
        onPointerUp={stopDrawing}
        onPointerCancel={stopDrawing}
      />

      <div className="draw-toolbar" ref={toolbarRef}>
        <div
          className="draw-grip"
          title="Drag to move"
          onPointerDown={startDrag}
          onPointerMove={onDrag}
          onPointerUp={endDrag}
          onPointerCancel={endDrag}
        >
          <GripVertical size={17} />
        </div>

        <div className="draw-toolbar-divider" />

        <button
          className={!isEraser ? "active" : ""}
          title="Pen"
          onClick={() => setIsEraser(false)}
        >
          <Pencil size={17} />
        </button>

        <button
          className={isEraser ? "active" : ""}
          title="Eraser"
          onClick={() => setIsEraser(true)}
        >
          <Eraser size={17} />
        </button>

        <div className="draw-toolbar-divider" />

        <label className="draw-color-picker" title="Choose color">
          <input
            type="color"
            value={color}
            onChange={(event) => {
              setColor(event.target.value);
              setIsEraser(false);
            }}
          />
        </label>

        <div className="draw-size-control" title="Brush thickness">
          <span>{brushSize}px</span>
          <input
            type="range"
            min="1"
            max="20"
            value={brushSize}
            onChange={(event) => setBrushSize(Number(event.target.value))}
          />
        </div>

        <div className="draw-toolbar-divider" />

        <button title="Clear all" onClick={clearCanvas}>
          <Trash2 size={17} />
        </button>

        <button title="Exit (Esc)" onClick={exitDrawing}>
          <X size={18} />
        </button>
      </div>
    </main>
  );
}

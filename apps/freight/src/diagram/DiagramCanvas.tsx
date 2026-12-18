// 運行図表の Canvas（T-405）：ホイールで時間軸の拡大・縮小、ドラッグで時間の移動、クリックで列車を選ぶ。
// trace: T-405
import { useEffect, useRef, useState } from "react";
import type { DiagramView } from "../ipc";
import { drawDiagram, hitTrain, MARGIN, MINUTE, type Ctx, type Viewport } from "./draw";

type Props = {
  view: DiagramView;
  window: [number, number];
  onWindow: (w: [number, number]) => void;
  selected: number | null;
  onSelect: (id: number | null) => void;
};

export function DiagramCanvas(p: Props) {
  const ref = useRef<HTMLCanvasElement | null>(null);
  const box = useRef<HTMLDivElement | null>(null);
  const [size, setSize] = useState({ width: 900, height: 420 });
  const drag = useRef<{ x: number; w: [number, number]; moved: boolean } | null>(null);

  useEffect(() => {
    const el = box.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((es) => {
      const r = es[0]?.contentRect;
      if (r && r.width > 50 && r.height > 50) {
        setSize({ width: Math.floor(r.width), height: Math.floor(r.height) });
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const vp: Viewport = { t0: p.window[0], t1: p.window[1], ...size };

  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    let ctx: CanvasRenderingContext2D | null = null;
    try {
      ctx = c.getContext("2d");
    } catch {
      ctx = null;
    }
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    c.width = size.width * dpr;
    c.height = size.height * dpr;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    drawDiagram(ctx as unknown as Ctx, p.view, vp, { selected: p.selected });
  }, [p.view, p.window[0], p.window[1], p.selected, size.width, size.height]);

  const local = (e: { clientX: number; clientY: number }) => {
    const r = ref.current?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  };

  return (
    <div
      ref={box}
      className="kr-diagram"
      style={{ position: "relative", width: "100%", height: "100%" }}
    >
      <canvas
        ref={ref}
        aria-label="運行図表"
        data-trains={p.view.trains.filter((t) => t.on_line).length}
        data-conflicts={p.view.conflicts.length}
        style={{ width: size.width, height: size.height, display: "block", cursor: "grab" }}
        onWheel={(e) => {
          const { x } = local(e);
          const [t0, t1] = p.window;
          const span = t1 - t0;
          if (span <= 0) return;
          const plotW = Math.max(1, size.width - MARGIN.left - MARGIN.right);
          const f = e.deltaY > 0 ? 1.25 : 0.8;
          const ns = Math.min(30 * 3_600_000, Math.max(10 * MINUTE, span * f));
          const r = Math.max(0, Math.min(1, (x - MARGIN.left) / plotW));
          const at = t0 + r * span;
          p.onWindow([at - ns * r, at + ns * (1 - r)]);
        }}
        onMouseDown={(e) => {
          drag.current = { x: e.clientX, w: p.window, moved: false };
        }}
        onMouseMove={(e) => {
          const d = drag.current;
          if (!d) return;
          const dx = e.clientX - d.x;
          if (Math.abs(dx) > 3) d.moved = true;
          if (!d.moved) return;
          const span = d.w[1] - d.w[0];
          const plotW = Math.max(1, size.width - MARGIN.left - MARGIN.right);
          const dt = (dx / plotW) * span;
          p.onWindow([d.w[0] - dt, d.w[1] - dt]);
        }}
        onMouseUp={(e) => {
          const d = drag.current;
          drag.current = null;
          if (!d || d.moved) return;
          const { x, y } = local(e);
          p.onSelect(hitTrain(p.view, vp, x, y));
        }}
        onMouseLeave={() => {
          drag.current = null;
        }}
      />
    </div>
  );
}

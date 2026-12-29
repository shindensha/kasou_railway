// 運行図表の Canvas（T-405・T-406）：ホイールで時間軸の拡大・縮小、空いた所のドラッグで時間の移動、
// クリックで列車を選ぶ、ダブルクリックで時刻表を開く。
// スジのドラッグで列車を平行移動、停車の線分の右端のドラッグで停車時間を変える（Shift＋区間で
// その区間から後だけ）。15 秒スナップ（Alt で 1 秒）。ドラッグ中はずらしたスジを先に描き、
// 離したときに保存する（拒まれれば元のスジに戻る）。
// 変更案と比べるときは、変わる前のスジを灰色で下に描く（T-508）。
// trace: T-405, T-406, T-508
import { useEffect, useMemo, useRef, useState } from "react";
import type { DiagramView, TrainView } from "../ipc";
import { drawDiagram, hitTrain, MARGIN, MINUTE, type Ctx, type Viewport } from "./draw";
import {
  fmtDelta,
  grabPoints,
  hitDrag,
  previewView,
  snapDrag,
  type DragPreview,
  type DragTarget,
} from "./edit";

type Props = {
  view: DiagramView;
  window: [number, number];
  onWindow: (w: [number, number]) => void;
  selected: number | null;
  busy?: boolean;
  onSelect: (id: number | null) => void;
  /** 列車全体をずらす。成功すれば true */
  onShift?: (train: number, dt: number) => Promise<boolean>;
  /** 駅の発車を dep にする（停車時間の変更）。成功すれば true */
  onDragStop?: (train: number, station: number, dep: number) => Promise<boolean>;
  /** 変更案と比べるときの、変わる前のスジ */
  ghosts?: TrainView[];
  /** ダブルクリック：時刻表で開く */
  onOpen?: (train: number) => void;
};

type Drag = {
  x: number;
  w: [number, number];
  moved: boolean;
  target: DragTarget | null;
  dt: number;
};

export function DiagramCanvas(p: Props) {
  const ref = useRef<HTMLCanvasElement | null>(null);
  const box = useRef<HTMLDivElement | null>(null);
  const [size, setSize] = useState({ width: 900, height: 420 });
  const drag = useRef<Drag | null>(null);
  const saving = useRef(false);
  // プレビューは作ったときのデータにだけ重ねる。新しいデータが来たら、そのまま保存の結果を描く
  const [held, setHeld] = useState<{ on: DiagramView; drag: DragPreview } | null>(null);
  const setPreview = (d: DragPreview | null) => setHeld(d && { on: p.view, drag: d });
  const preview = held?.on === p.view ? held.drag : null;
  const [tip, setTip] = useState<{ x: number; y: number; text: string } | null>(null);
  const [cursor, setCursor] = useState("grab");
  const locked = () => Boolean(p.busy) || saving.current;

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
  const shown = useMemo(() => previewView(p.view, preview), [p.view, preview]);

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
    drawDiagram(ctx as unknown as Ctx, shown, vp, { selected: p.selected, ghosts: p.ghosts });
  }, [shown, p.ghosts, p.window[0], p.window[1], p.selected, size.width, size.height]);

  const local = (e: { clientX: number; clientY: number }) => {
    const r = ref.current?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  };
  const plotW = Math.max(1, size.width - MARGIN.left - MARGIN.right);
  const editable = !!(p.onShift && p.onDragStop);
  const grab = editable ? grabPoints(p.view, vp, p.selected) : { move: null, stop: null };

  const finish = (d: Drag) => {
    const t = d.target;
    if (!t || d.dt === 0) {
      setPreview(null);
      return;
    }
    const req =
      t.kind === "move"
        ? p.onShift?.(t.train, d.dt)
        : p.onDragStop?.(t.train, t.station, t.dep0 + d.dt);
    if (!req) {
      setPreview(null);
      return;
    }
    saving.current = true;
    void req.finally(() => {
      saving.current = false;
      setPreview(null);
    });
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
        data-ghosts={p.ghosts?.length}
        data-grab-move={grab.move?.join(",")}
        data-grab-stop={grab.stop?.join(",")}
        style={{ width: size.width, height: size.height, display: "block", cursor }}
        onWheel={(e) => {
          const { x } = local(e);
          const [t0, t1] = p.window;
          const span = t1 - t0;
          if (span <= 0) return;
          const f = e.deltaY > 0 ? 1.25 : 0.8;
          const ns = Math.min(30 * 3_600_000, Math.max(10 * MINUTE, span * f));
          const r = Math.max(0, Math.min(1, (x - MARGIN.left) / plotW));
          const at = t0 + r * span;
          p.onWindow([at - ns * r, at + ns * (1 - r)]);
        }}
        onMouseDown={(e) => {
          if (e.button !== 0 || locked()) return;
          const { x, y } = local(e);
          const target = editable ? hitDrag(p.view, vp, x, y, e.shiftKey) : null;
          drag.current = { x: e.clientX, w: p.window, moved: false, target, dt: 0 };
        }}
        onMouseMove={(e) => {
          const d = drag.current;
          const { x, y } = local(e);
          if (!d) {
            if (!editable || locked()) return;
            const h = hitDrag(p.view, vp, x, y, e.shiftKey);
            setCursor(h ? (h.kind === "stop" ? "ew-resize" : "move") : "grab");
            return;
          }
          const dx = e.clientX - d.x;
          if (Math.abs(dx) > 3) d.moved = true;
          if (!d.moved) return;
          const span = d.w[1] - d.w[0];
          const raw = (dx / plotW) * span;
          if (d.target) {
            const dt = snapDrag(d.target, raw, e.altKey);
            d.dt = dt;
            setPreview({
              train: d.target.train,
              stop: d.target.kind === "stop" ? d.target.stop : null,
              dt,
            });
            setTip({
              x,
              y,
              text: `${d.target.kind === "stop" ? "発車" : "移動"} ${fmtDelta(dt)}`,
            });
            return;
          }
          p.onWindow([d.w[0] - raw, d.w[1] - raw]);
        }}
        onMouseUp={(e) => {
          const d = drag.current;
          drag.current = null;
          setTip(null);
          if (!d) return;
          if (d.moved && d.target) {
            p.onSelect(d.target.train);
            finish(d);
            return;
          }
          if (d.moved) return;
          const { x, y } = local(e);
          p.onSelect(hitTrain(p.view, vp, x, y));
        }}
        onDoubleClick={(e) => {
          if (e.button !== 0 || locked()) return;
          const { x, y } = local(e);
          const id = hitTrain(p.view, vp, x, y);
          if (id != null) p.onOpen?.(id);
        }}
        onMouseLeave={() => {
          const d = drag.current;
          drag.current = null;
          setTip(null);
          if (d?.target) setPreview(null);
        }}
      />
      {tip ? (
        <div
          className="kr-diagram-tip"
          role="status"
          style={{
            position: "absolute",
            left: Math.max(4, Math.min(size.width - 110, tip.x + 12)),
            top: Math.max(4, tip.y - 24),
          }}
        >
          {tip.text}
        </div>
      ) : null}
    </div>
  );
}

// 運行図表の描画（T-405、DES-06 §10.1）。横軸は時刻、縦軸は駅のキロ程。
// Canvas 2D の文脈だけに依存する純粋な関数にし、テストでは記録用の文脈で描く。
// trace: T-405, T-502
import type { ConflictView, DiagramMark, DiagramView, TrainView } from "../ipc";

export const MARGIN = { left: 96, right: 24, top: 26, bottom: 12 };

export type Viewport = {
  /** 表示の左端・右端の時刻 [ms] */
  t0: number;
  t1: number;
  width: number;
  height: number;
};

export type Layout = {
  x: (t: number) => number;
  y: (km: number) => number;
  t: (x: number) => number;
  kmMin: number;
  kmMax: number;
};

/** 描画に使う文脈の最小限（CanvasRenderingContext2D の一部）。 */
export type Ctx = Pick<
  CanvasRenderingContext2D,
  | "beginPath"
  | "moveTo"
  | "lineTo"
  | "stroke"
  | "fill"
  | "arc"
  | "fillRect"
  | "clearRect"
  | "fillText"
  | "setLineDash"
  | "closePath"
> & {
  strokeStyle: string | CanvasGradient | CanvasPattern;
  fillStyle: string | CanvasGradient | CanvasPattern;
  lineWidth: number;
  font: string;
  textAlign: CanvasTextAlign;
  textBaseline: CanvasTextBaseline;
  globalAlpha: number;
  save?: () => void;
  restore?: () => void;
  rect?: (x: number, y: number, w: number, h: number) => void;
  clip?: () => void;
};

export const HOUR = 3_600_000;
export const MINUTE = 60_000;

/** 時刻 [ms] を H:MM:SS（秒が 0 なら H:MM）に。24 時以降もそのまま、負の時刻も符号つき。 */
export function fmtTime(ms: number | null | undefined, withSec = false): string {
  if (ms == null) return "";
  const s = Math.round(ms / 1000);
  const neg = s < 0;
  const a = Math.abs(s);
  const h = Math.floor(a / 3600);
  const m = Math.floor((a % 3600) / 60);
  const sec = a % 60;
  const base = `${h}:${String(m).padStart(2, "0")}`;
  const out = withSec || sec !== 0 ? `${base}:${String(sec).padStart(2, "0")}` : base;
  return neg ? `-${out}` : out;
}

/** 「10:04」「10:04:30」「9:05」を ms に。読めなければ null。 */
export function parseTime(s: string): number | null {
  const m = /^\s*(\d{1,2}):(\d{2})(?::(\d{2}))?\s*$/.exec(s);
  if (!m) return null;
  const h = Number(m[1]);
  const mi = Number(m[2]);
  const se = Number(m[3] ?? 0);
  if (h > 47 || mi > 59 || se > 59) return null;
  return (h * 3600 + mi * 60 + se) * 1000;
}

export function layout(view: DiagramView, vp: Viewport): Layout {
  const kms = view.stations.map((s) => s.km);
  const kmMin = kms.length ? Math.min(...kms) : 0;
  const kmMax = kms.length ? Math.max(...kms) : 1;
  const span = kmMax - kmMin || 1;
  const w = Math.max(1, vp.width - MARGIN.left - MARGIN.right);
  const h = Math.max(1, vp.height - MARGIN.top - MARGIN.bottom);
  const dt = vp.t1 - vp.t0 || 1;
  return {
    x: (t) => MARGIN.left + ((t - vp.t0) / dt) * w,
    y: (km) => MARGIN.top + ((km - kmMin) / span) * h,
    t: (x) => vp.t0 + ((x - MARGIN.left) / w) * dt,
    kmMin,
    kmMax,
  };
}

/** スジの点（時刻・キロ程）。停車は着と発の2点。 */
export function trainPoints(t: TrainView): [number, number][] {
  const out: [number, number][] = [];
  for (const s of t.stops) {
    if (s.km == null) continue;
    const a = s.arr ?? s.dep;
    const d = s.dep ?? s.arr;
    if (a == null || d == null) continue;
    out.push([a, s.km]);
    if (d > a) out.push([d, s.km]);
  }
  return out;
}

/** 表示の時間帯に掛かる列車だけ（5,000 本でも描く数を絞る）。 */
export function visibleTrains(view: DiagramView, vp: Viewport): TrainView[] {
  return view.trains.filter((t) => {
    if (!t.on_line) return false;
    let lo = Infinity;
    let hi = -Infinity;
    for (const s of t.stops) {
      const a = s.arr ?? s.dep;
      const d = s.dep ?? s.arr;
      if (a != null) lo = Math.min(lo, a);
      if (d != null) hi = Math.max(hi, d);
    }
    return hi >= vp.t0 && lo <= vp.t1;
  });
}

function gridStep(dt: number) {
  // 目盛の間隔：表示幅に応じて 5 分〜2 時間
  const steps = [5 * MINUTE, 10 * MINUTE, 15 * MINUTE, 30 * MINUTE, HOUR, 2 * HOUR];
  return steps.find((s) => dt / s <= 16) ?? 4 * HOUR;
}

function dash(style: string): number[] {
  if (style === "dashed") return [6, 4];
  if (style === "dashdot") return [8, 3, 2, 3];
  return [];
}

function drawMark(ctx: Ctx, L: Layout, vp: Viewport, m: DiagramMark) {
  if (m.t < vp.t0 || m.t > vp.t1) return;
  const x = L.x(m.t);
  const y = L.y(m.km);
  ctx.setLineDash([]);
  ctx.lineWidth = 1.5;
  ctx.strokeStyle = "#1b5e20";
  ctx.beginPath();
  if (m.kind === "cross") {
    ctx.arc(x, y, 5, 0, Math.PI * 2);
  } else {
    ctx.moveTo(x + 5, y - 5);
    ctx.lineTo(x - 5, y);
    ctx.lineTo(x + 5, y + 5);
    ctx.closePath();
  }
  ctx.stroke();
}

function drawConflict(ctx: Ctx, L: Layout, vp: Viewport, c: ConflictView) {
  if (c.km_from == null || c.km_to == null) return;
  if (c.end < vp.t0 || c.start > vp.t1) return;
  const x0 = L.x(c.start);
  const x1 = L.x(c.end);
  const yTop = MARGIN.top;
  const yBot = vp.height - MARGIN.bottom;
  const y0 = Math.max(yTop, Math.min(yBot, L.y(c.km_from)));
  const y1 = Math.max(yTop, Math.min(yBot, L.y(c.km_to)));
  ctx.globalAlpha = 0.25;
  ctx.fillStyle = "#d32f2f";
  ctx.fillRect(
    Math.min(x0, x1),
    Math.min(y0, y1),
    Math.max(2, Math.abs(x1 - x0)),
    Math.max(2, Math.abs(y1 - y0)),
  );
  ctx.globalAlpha = 1;
  const cx = (x0 + x1) / 2;
  const cy = (y0 + y1) / 2;
  ctx.setLineDash([]);
  ctx.strokeStyle = "#d32f2f";
  ctx.lineWidth = 2;
  ctx.beginPath();
  ctx.moveTo(cx - 5, cy - 5);
  ctx.lineTo(cx + 5, cy + 5);
  ctx.moveTo(cx + 5, cy - 5);
  ctx.lineTo(cx - 5, cy + 5);
  ctx.stroke();
}

export type DrawOptions = {
  selected?: number | null;
  showLabels?: boolean;
  /** 変更案と比べるときの、変わる前のスジ。灰色で先に描く（T-508） */
  ghosts?: TrainView[];
};

/** 図表を描く。描いた列車の数を返す。 */
export function drawDiagram(
  ctx: Ctx,
  view: DiagramView,
  vp: Viewport,
  o: DrawOptions = {},
): number {
  const L = layout(view, vp);
  ctx.clearRect(0, 0, vp.width, vp.height);
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, vp.width, vp.height);
  // 時刻の目盛
  const step = gridStep(vp.t1 - vp.t0);
  ctx.font = "11px sans-serif";
  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  ctx.lineWidth = 1;
  for (let t = Math.ceil(vp.t0 / step) * step; t <= vp.t1; t += step) {
    const x = L.x(t);
    ctx.setLineDash(t % HOUR === 0 ? [] : [2, 3]);
    ctx.strokeStyle = t % HOUR === 0 ? "#9e9e9e" : "#e0e0e0";
    ctx.beginPath();
    ctx.moveTo(x, MARGIN.top);
    ctx.lineTo(x, vp.height - MARGIN.bottom);
    ctx.stroke();
    ctx.fillStyle = "#555555";
    ctx.fillText(fmtTime(t), x, 6);
  }
  // 駅
  ctx.setLineDash([]);
  ctx.textAlign = "right";
  ctx.textBaseline = "middle";
  for (const s of view.stations) {
    const y = L.y(s.km);
    ctx.strokeStyle = "#bdbdbd";
    ctx.beginPath();
    ctx.moveTo(MARGIN.left, y);
    ctx.lineTo(vp.width - MARGIN.right, y);
    ctx.stroke();
    ctx.fillStyle = "#222222";
    ctx.fillText(`${s.name} ${s.km.toFixed(1)}`, MARGIN.left - 6, y);
  }
  // スジ・交換/追越し印・競合はプロット領域内にクリップする
  const clipped = Boolean(ctx.save && ctx.restore && ctx.rect && ctx.clip);
  if (clipped) {
    ctx.save!();
    ctx.beginPath();
    ctx.rect!(
      MARGIN.left,
      MARGIN.top,
      Math.max(1, vp.width - MARGIN.left - MARGIN.right),
      Math.max(1, vp.height - MARGIN.top - MARGIN.bottom),
    );
    ctx.clip!();
  }
  if (o.ghosts?.length) {
    ctx.strokeStyle = "#9e9e9e";
    ctx.lineWidth = 1.4;
    ctx.setLineDash([]);
    for (const t of o.ghosts) {
      const pts = trainPoints(t);
      if (!t.on_line || pts.length < 2) continue;
      ctx.beginPath();
      pts.forEach(([tt, km], i) =>
        i === 0 ? ctx.moveTo(L.x(tt), L.y(km)) : ctx.lineTo(L.x(tt), L.y(km)),
      );
      ctx.stroke();
    }
  }
  const trains = visibleTrains(view, vp);
  const labels = o.showLabels ?? trains.length <= 400;
  ctx.textAlign = "left";
  ctx.textBaseline = "bottom";
  for (const t of trains) {
    const pts = trainPoints(t);
    if (pts.length < 2) continue;
    const sel = t.id === o.selected;
    ctx.strokeStyle = t.color;
    ctx.lineWidth = sel ? 3 : 1.4;
    ctx.setLineDash(dash(t.line_style));
    ctx.beginPath();
    pts.forEach(([tt, km], i) =>
      i === 0 ? ctx.moveTo(L.x(tt), L.y(km)) : ctx.lineTo(L.x(tt), L.y(km)),
    );
    ctx.stroke();
    if (labels || sel) {
      const [tt, km] = pts[0]!;
      const ly = L.y(km);
      const below = ly - 14 < MARGIN.top;
      ctx.textBaseline = below ? "top" : "bottom";
      ctx.fillStyle = t.color;
      ctx.fillText(t.number, L.x(tt) + 3, below ? ly + 3 : ly - 2);
    }
  }
  for (const m of view.marks) drawMark(ctx, L, vp, m);
  for (const c of view.conflicts) drawConflict(ctx, L, vp, c);
  if (clipped) ctx.restore!();
  return trains.length;
}

/** 点 (x, y) に最も近いスジ（`tol` px 以内）。プロット領域外は無視する。 */
export function hitTrain(
  view: DiagramView,
  vp: Viewport,
  x: number,
  y: number,
  tol = 6,
): number | null {
  if (
    x < MARGIN.left ||
    x > vp.width - MARGIN.right ||
    y < MARGIN.top ||
    y > vp.height - MARGIN.bottom
  ) {
    return null;
  }
  const L = layout(view, vp);
  let best: number | null = null;
  let bestD = tol;
  for (const t of visibleTrains(view, vp)) {
    const pts = trainPoints(t).map(([tt, km]) => [L.x(tt), L.y(km)] as const);
    for (let i = 1; i < pts.length; i++) {
      const [ax, ay] = pts[i - 1]!;
      const [bx, by] = pts[i]!;
      const dx = bx - ax;
      const dy = by - ay;
      const len2 = dx * dx + dy * dy || 1;
      const f = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / len2));
      const d = Math.hypot(x - (ax + f * dx), y - (ay + f * dy));
      if (d < bestD) {
        bestD = d;
        best = t.id;
      }
    }
  }
  return best;
}

/** 列車がすべて入る時間帯（前後 15 分）。列車がなければ 6:00〜10:00。 */
export function fitWindow(view: DiagramView): [number, number] {
  let lo = Infinity;
  let hi = -Infinity;
  for (const t of view.trains) {
    if (!t.on_line) continue;
    for (const [tt] of trainPoints(t)) {
      lo = Math.min(lo, tt);
      hi = Math.max(hi, tt);
    }
  }
  if (!Number.isFinite(lo)) return [6 * HOUR, 10 * HOUR];
  const start = lo >= 0 ? Math.max(0, lo - 15 * MINUTE) : lo - 15 * MINUTE;
  return [start, Math.max(hi, lo + 30 * MINUTE) + 15 * MINUTE];
}

// 性能曲線の点の操作と検証（T-303、05章 §1.3）。サービス側の検証（rail-runcalc の PerfCurve::validate、
// E-VEH-301）と同じ規則を画面でも先に確かめる。
// trace: T-303

/** 曲線の種類：加速度（km/h/s）・減速度（km/h/s）・引張力（kN） */
export type CurveKind = "accel" | "decel" | "force";

export type Pt = [number, number];

/** 値の上限（サービスと同じ） */
export function maxY(kind: CurveKind): number {
  return kind === "force" ? 2000 : 20;
}

/** 値の刻み（ドラッグで丸める） */
export function yStep(kind: CurveKind): number {
  return kind === "force" ? 1 : 0.05;
}

/** 速度の刻み（km/h） */
export const V_STEP = 1;

const round = (x: number, step: number) => Math.round(x / step) * step;
const tidy = (x: number) => Math.round(x * 1000) / 1000;

/** 曲線の誤り（なければ空）。点の番号は 1 から */
export function curveIssues(pts: Pt[], kind: CurveKind): string[] {
  const out: string[] = [];
  if (pts.length === 0) return ["点が1つもありません"];
  const max = maxY(kind);
  pts.forEach(([v, y], i) => {
    const n = i + 1;
    if (!Number.isFinite(v) || !Number.isFinite(y)) {
      out.push(`${n} 番目の点：数で入れてください`);
      return;
    }
    if (v < 0) out.push(`${n} 番目の点：速度は 0 以上です`);
    if (i > 0 && v <= pts[i - 1]![0]) out.push(`${n} 番目の点：速度は前の点より大きくしてください`);
    if (y < 0 || y > max) out.push(`${n} 番目の点：値は 0〜${max} です`);
  });
  if (out.length === 0 && valueAt(pts, 0) <= 0) out.push("速度 0 の値は 0 より大きくしてください");
  return out;
}

/** 速度 v での値（点の間は直線、範囲の外は端の値） */
export function valueAt(pts: Pt[], v: number): number {
  if (pts.length === 0) return 0;
  if (v <= pts[0]![0]) return pts[0]![1];
  for (let i = 1; i < pts.length; i++) {
    const [v0, y0] = pts[i - 1]!;
    const [v1, y1] = pts[i]!;
    if (v <= v1) return y0 + ((y1 - y0) * (v - v0)) / Math.max(v1 - v0, 1e-9);
  }
  return pts[pts.length - 1]![1];
}

/**
 * 点 i を (v, y) へ動かす。速度は前後の点の間（刻み 1 km/h 以上あける）、値は 0〜上限に収め、刻みで丸める。
 * 先頭の点が速度 0 なら、速度は 0 のまま（起動時の値の点）。
 */
export function movePoint(
  pts: Pt[],
  i: number,
  v: number,
  y: number,
  kind: CurveKind,
  vmax: number,
): Pt[] {
  if (i < 0 || i >= pts.length) return pts;
  const lo = i === 0 ? 0 : pts[i - 1]![0] + V_STEP;
  const hi = i === pts.length - 1 ? Math.max(vmax, lo) : pts[i + 1]![0] - V_STEP;
  let nv = Math.min(Math.max(round(v, V_STEP), lo), Math.max(hi, lo));
  if (i === 0 && pts[0]![0] === 0) nv = 0;
  const ny = Math.min(Math.max(round(y, yStep(kind)), 0), maxY(kind));
  const out = pts.map((p) => [p[0], p[1]] as Pt);
  out[i] = [tidy(nv), tidy(ny)];
  return out;
}

/** 速度 v に点を足す（値は曲線の上の値）。同じ速度の点があれば足さない */
export function addPoint(pts: Pt[], v: number, kind: CurveKind, vmax: number): Pt[] {
  const nv = Math.min(Math.max(round(v, V_STEP), 0), Math.max(vmax, 0));
  if (pts.some((p) => Math.abs(p[0] - nv) < V_STEP / 2)) return pts;
  const ny = tidy(Math.min(Math.max(round(valueAt(pts, nv), yStep(kind)), 0), maxY(kind)));
  return [...pts, [nv, ny] as Pt].sort((a, b) => a[0] - b[0]);
}

/** 点 i を消す（最後の1点は消さない） */
export function removePoint(pts: Pt[], i: number): Pt[] {
  if (pts.length <= 1 || i < 0 || i >= pts.length) return pts;
  return pts.filter((_, k) => k !== i);
}

/** 表の数値入力で点 i の速度か値を直す（検証は curveIssues） */
export function setCell(pts: Pt[], i: number, col: 0 | 1, value: number): Pt[] {
  return pts.map((p, k) => (k === i ? (col === 0 ? [value, p[1]] : [p[0], value]) : p) as Pt);
}

// 運行図表のドラッグ編集（T-406、DES-06 §10.2）。当たり判定・スナップ・プレビューを純粋な関数にする。
// - スジをドラッグ：列車全体を平行移動（15 秒スナップ、Alt で 1 秒）
// - 停車の線分の右端（発車の点）をドラッグ：その駅の停車時間を変え、後の駅は連動して動く
// - Shift＋区間をドラッグ：その区間の手前の駅の発車から後だけを動かす（その駅の停車時間が変わる）
// trace: T-406
import type { DiagramView, TrainView } from "../ipc";
import { layout, MARGIN, visibleTrains, type Viewport } from "./draw";

export const SNAP_MS = 15_000;

export type DragTarget =
  | { kind: "move"; train: number }
  | { kind: "stop"; train: number; stop: number; station: number; dep0: number; arr0: number };

/** 列車の時刻のずらし（プレビュー用）。stop = null なら全体。 */
export type DragPreview = { train: number; stop: number | null; dt: number };

function inPlot(vp: Viewport, x: number, y: number) {
  return (
    x >= MARGIN.left &&
    x <= vp.width - MARGIN.right &&
    y >= MARGIN.top &&
    y <= vp.height - MARGIN.bottom
  );
}

function segDist(x: number, y: number, ax: number, ay: number, bx: number, by: number) {
  const dx = bx - ax;
  const dy = by - ay;
  const len2 = dx * dx + dy * dy || 1;
  const f = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / len2));
  return Math.hypot(x - (ax + f * dx), y - (ay + f * dy));
}

/** 停車駅の発車の点（停車の線分の右端）。始発・終着・通過は除く。 */
function stopEnds(t: TrainView): { stop: number; dep: number; arr: number; km: number }[] {
  const out = [];
  for (let i = 1; i + 1 < t.stops.length; i++) {
    const s = t.stops[i]!;
    if (s.kind === "pass" || s.km == null || s.dep == null) continue;
    out.push({ stop: i, dep: s.dep, arr: s.arr ?? s.dep, km: s.km });
  }
  return out;
}

/**
 * 押した位置で何をドラッグするか。発車の点（tol 以内）を先に、なければスジ。
 * `shift` なら区間の手前の駅から後だけを動かす。
 */
export function hitDrag(
  view: DiagramView,
  vp: Viewport,
  x: number,
  y: number,
  shift = false,
  tol = 6,
): DragTarget | null {
  if (!inPlot(vp, x, y)) return null;
  const L = layout(view, vp);
  const trains = visibleTrains(view, vp).filter((t) => t.line_id === view.line_id);
  // 発車の点
  let best: DragTarget | null = null;
  let bestD = tol;
  for (const t of trains) {
    for (const e of stopEnds(t)) {
      const d = Math.hypot(x - L.x(e.dep), y - L.y(e.km));
      if (d < bestD) {
        bestD = d;
        const st = t.stops[e.stop]!;
        best = {
          kind: "stop",
          train: t.id,
          stop: e.stop,
          station: st.station,
          dep0: e.dep,
          arr0: e.arr,
        };
      }
    }
  }
  if (best) return best;
  // スジ（区間と停車の線分）
  bestD = tol;
  let hit: { t: TrainView; from: number } | null = null;
  for (const t of trains) {
    let prev: { i: number; x: number; y: number } | null = null;
    for (let i = 0; i < t.stops.length; i++) {
      const s = t.stops[i]!;
      if (s.km == null) continue;
      const a = s.arr ?? s.dep;
      const dp = s.dep ?? s.arr;
      if (a == null || dp == null) continue;
      const ay = L.y(s.km);
      if (prev) {
        const d = segDist(x, y, prev.x, prev.y, L.x(a), ay);
        if (d < bestD) {
          bestD = d;
          hit = { t, from: prev.i };
        }
      }
      if (dp > a) {
        const d = segDist(x, y, L.x(a), ay, L.x(dp), ay);
        if (d < bestD) {
          bestD = d;
          hit = { t, from: i };
        }
      }
      prev = { i, x: L.x(dp), y: ay };
    }
  }
  if (!hit) return null;
  const { t, from } = hit;
  if (!shift || from === 0 || from + 1 >= t.stops.length) return { kind: "move", train: t.id };
  const st = t.stops[from]!;
  const dep0 = st.dep ?? st.arr ?? 0;
  return {
    kind: "stop",
    train: t.id,
    stop: from,
    station: st.station,
    dep0,
    arr0: st.arr ?? dep0,
  };
}

/** マウスの動き（時刻の差）をスナップした差にする。停車は発車の時刻そのものを刻みにそろえ、着より前にしない。 */
export function snapDrag(target: DragTarget, rawDt: number, fine: boolean): number {
  const step = fine ? 1000 : SNAP_MS;
  if (target.kind === "move") return Math.round(rawDt / step) * step || 0;
  const dep = Math.max(target.arr0, Math.round((target.dep0 + rawDt) / step) * step);
  return dep - target.dep0 || 0;
}

/** ドラッグ中の見た目：列車の時刻をずらした図表のデータ（競合の帯は動かさない）。 */
export function previewView(view: DiagramView, p: DragPreview | null): DiagramView {
  if (!p || p.dt === 0) return view;
  const add = (v: number | null) => (v == null ? v : v + p.dt);
  return {
    ...view,
    trains: view.trains.map((t) =>
      t.id !== p.train
        ? t
        : {
            ...t,
            stops: t.stops.map((s, i) => {
              if (p.stop == null || i > p.stop) return { ...s, arr: add(s.arr), dep: add(s.dep) };
              // 通過駅（arr == null）を Shift＋ドラッグで遅らせるときも停車線分として見せる
              if (i === p.stop) return { ...s, arr: s.arr ?? s.dep, dep: add(s.dep ?? s.arr) };
              return s;
            }),
          },
    ),
  };
}

/** 差の表示（+1:30・-0:15）。 */
export function fmtDelta(ms: number): string {
  const s = Math.round(Math.abs(ms) / 1000);
  return `${ms < 0 ? "-" : "+"}${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** 列車をつかむ点（試験・操作の手がかり）：最初の区間の中ほどと、最初の停車駅の発車の点。 */
export function grabPoints(
  view: DiagramView,
  vp: Viewport,
  id: number | null,
): { move: [number, number] | null; stop: [number, number] | null } {
  const t = view.trains.find((x) => x.id === id);
  if (!t) return { move: null, stop: null };
  const L = layout(view, vp);
  const pts = t.stops.filter((s) => s.km != null && (s.arr ?? s.dep) != null);
  let move: [number, number] | null = null;
  if (pts.length >= 2) {
    const a = pts[0]!;
    const b = pts[1]!;
    const ta = a.dep ?? a.arr!;
    const tb = b.arr ?? b.dep!;
    move = [Math.round((L.x(ta) + L.x(tb)) / 2), Math.round((L.y(a.km!) + L.y(b.km!)) / 2)];
  }
  const e = stopEnds(t)[0];
  return { move, stop: e ? [Math.round(L.x(e.dep)), Math.round(L.y(e.km))] : null };
}

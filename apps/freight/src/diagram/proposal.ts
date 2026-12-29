// 変更案の比較に使う計算（T-508）：列車の変更点、今のダイヤが案の前提と同じか、図への重ね方。
// trace: T-508
import type { AdjustRelax, DiagramView, LineStation, Proposal, StopView, TrainView } from "../ipc";
import { fmtTime } from "./draw";

/** 時刻の変化を「+2分30秒」に */
export function fmtShift(ms: number): string {
  if (!Number.isFinite(ms)) return "+0秒";
  const s = Math.round(Math.abs(ms) / 1000);
  if (s === 0) return "+0秒";
  const m = Math.floor(s / 60);
  const text = m === 0 ? `${s}秒` : s % 60 === 0 ? `${m}分` : `${m}分${s % 60}秒`;
  return `${ms < 0 ? "−" : "+"}${text}`;
}

/** 段階的に足す対策をまとめる（同じ対策の重複を防ぎ、待機上限は大きい方に統合） */
export function mergeRelax(base: AdjustRelax[], more: AdjustRelax[]): AdjustRelax[] {
  const out: AdjustRelax[] = [];
  for (const r of [...base, ...more]) {
    if (r.kind === "max_wait") {
      const i = out.findIndex((x) => x.kind === "max_wait");
      if (i >= 0) {
        const prev = out[i] as { kind: "max_wait"; s: number };
        out[i] = { kind: "max_wait", s: Math.max(prev.s, r.s) };
        continue;
      }
    } else if (
      out.some(
        (x) =>
          x.kind === r.kind &&
          (x.kind !== "unpin" || (r.kind === "unpin" && x.train === r.train)) &&
          (x.kind !== "unpin_track" ||
            (r.kind === "unpin_track" && x.train === r.train && x.station === r.station)),
      )
    ) {
      continue;
    }
    out.push(r);
  }
  return out;
}

function trackName(stations: LineStation[], s: StopView): string {
  const st = stations.find((x) => x.id === s.station);
  // 決めていなければ、路線の線路（はじめの1本）
  if (s.track == null) return st?.tracks[0]?.[1] ?? "本線";
  return st?.tracks.find((x) => x[0] === s.track)?.[1] ?? `線路 ${s.track}`;
}

/** 列車の変更点（旧 → 新）を駅の順に。停車の数が違うものは比べない */
export function trainDiff(a: TrainView, b: TrainView, stations: LineStation[]): string[] {
  const out: string[] = [];
  if (a.no_auto !== b.no_auto) {
    out.push(b.no_auto ? "「自動調整で変えない」にする" : "「自動調整で変えない」を外す");
  }
  b.stops.forEach((n, i) => {
    const o = a.stops[i];
    if (!o || o.station !== n.station) return;
    const parts: string[] = [];
    const time = (x: number | null, y: number | null, what: string) => {
      if (x === y || y == null) return;
      parts.push(
        x == null
          ? `${fmtTime(y, true)} ${what}`
          : `${fmtTime(x, true)} → ${fmtTime(y, true)} ${what}（${fmtShift(y - x)}）`,
      );
    };
    if (o.kind !== n.kind && n.kind === "opstop") parts.push("運転停車を足す");
    time(o.arr, n.arr, "着");
    time(o.dep, n.dep, n.kind === "pass" ? "通過" : "発");
    if (o.track !== n.track) {
      const [x, y] = [trackName(stations, o), trackName(stations, n)];
      if (x !== y) parts.push(`${x} → ${y}`);
    }
    if (o.pinned && !n.pinned) parts.push("時刻の固定を外す");
    if (o.track_pinned && !n.track_pinned) parts.push("番線の固定を外す");
    if (parts.length > 0) out.push(`${n.station_name}：${parts.join("、")}`);
  });
  return out;
}

/** 今のダイヤが、案を作ったとき（`base`）と同じか */
export function sameTrains(base: TrainView[], now: TrainView[]): boolean {
  if (base === now) return true;
  return (
    base.length === now.length &&
    base.every((t, i) => t === now[i] || JSON.stringify(t) === JSON.stringify(now[i]))
  );
}

export type Overlay = {
  /** 案を採用した後の図表 */
  view: DiagramView;
  /** 変わる列車の、今のスジ（灰色で描く） */
  ghosts: TrainView[];
};

/** 案（`picked` があればその列車だけ）を図表に重ねる。 */
export function overlay(v: DiagramView, p: Proposal, picked: ReadonlySet<number>): Overlay {
  const after = new Map(p.trains.filter((t) => picked.has(t.id)).map((t) => [t.id, t]));
  const all = after.size === p.trains.length;
  return {
    view: {
      ...v,
      trains: v.trains.map((t) => after.get(t.id) ?? t),
      // 一部だけのときの交換・競合は、採用した後に調べ直すので、ここには出さない
      marks: all ? p.marks : [],
      conflicts: all ? p.conflicts : [],
    },
    ghosts: v.trains.filter((t) => after.has(t.id)),
  };
}

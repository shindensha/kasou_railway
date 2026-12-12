// 配線図（模式図、T-201）：駅の線路を、駅の軸に沿った距離（横）と線間の段（縦）で描く。
// 線路網と同じ線路を表示するだけで、独自の線路は持たない（STN-016）。
// 設計の Konva の代わりに SVG で描く（画面のテストと E2E で要素を直接扱えるため）。
// trace: T-201, T-202, T-203
import type { PlatformView, StationDetail } from "../ipc";
import { trackName } from "./labels";

export type Pick =
  { kind: "track"; id: number } | { kind: "switch"; id: number } | { kind: "platform"; id: number };

type Props = {
  detail: StationDetail;
  selected: Pick | null;
  onSelect: (p: Pick | null) => void;
};

const W = 1000;
const LANE_PX = 44;
const PAD_X = 40;
const PAD_Y = 36;

const CLASS_COLOR: Record<string, string> = {
  main: "#1f4e79",
  submain: "#2e86c1",
  siding: "#7f8c8d",
  depot: "#8e44ad",
};

/** 線路の段が最も長く続く所（ホーム・番線名を置く段） */
function bodyLane(points: [number, number][]): number {
  let best = points[0]?.[1] ?? 0;
  let bestLen = -1;
  for (let i = 0; i + 1 < points.length; i++) {
    const [x0, l0] = points[i]!;
    const [x1, l1] = points[i + 1]!;
    if (l0 === l1 && Math.abs(x1 - x0) > bestLen) {
      bestLen = Math.abs(x1 - x0);
      best = l0;
    }
  }
  return best;
}

export function Schematic({ detail, selected, onSelect }: Props) {
  const L = detail.layout;
  const span = Math.max(L.x_max - L.x_min, 1);
  const lanes = L.lane_max - L.lane_min;
  const H = PAD_Y * 2 + Math.max(lanes, 1) * LANE_PX;
  const sx = (x: number) => PAD_X + ((W - 2 * PAD_X) * (x - L.x_min)) / span;
  const sy = (lane: number) => PAD_Y + (L.lane_max - lane) * LANE_PX;
  const isSel = (k: Pick["kind"], id: number) => selected?.kind === k && selected.id === id;
  const trackById = new Map(detail.tracks.map((t) => [t.id, t]));
  const segById = new Map(L.segs.map((s) => [s.id, s]));

  /** ホームの位置：線路の a 端からの距離を、配線図の横位置に直す（線路の両端の間で比例） */
  const platformRect = (p: PlatformView) => {
    const seg = segById.get(p.segment);
    const t = trackById.get(p.segment);
    if (!seg || !t || seg.points.length < 2) return null;
    const x0 = seg.points[0]![0];
    const x1 = seg.points[seg.points.length - 1]![0];
    const at = (m: number) => x0 + ((x1 - x0) * m) / Math.max(t.length_m, 1);
    const a = sx(Math.min(at(p.from_m), at(p.to_m)));
    const b = sx(Math.max(at(p.from_m), at(p.to_m)));
    const lane = bodyLane(seg.points);
    // 線路が軸と同じ向き（x が増える）なら、a→b の左は配線図の上
    const forward = x1 >= x0;
    const up = (p.side === "left") === forward;
    const y = sy(lane) + (up ? -LANE_PX * 0.45 : LANE_PX * 0.15);
    return { x: a, y, w: Math.max(b - a, 4), h: LANE_PX * 0.3 };
  };

  return (
    <svg
      className="kr-schematic"
      viewBox={`0 0 ${W} ${H}`}
      role="img"
      aria-label={`配線図：${detail.station.name}`}
      onClick={() => onSelect(null)}
    >
      {detail.platforms.map((p) => {
        const r = platformRect(p);
        if (!r) return null;
        return (
          <g key={`p${p.id}`}>
            <rect
              x={r.x}
              y={r.y}
              width={r.w}
              height={r.h}
              className={`kr-sch-platform${isSel("platform", p.id) ? " is-selected" : ""}`}
              data-testid={`platform-${p.id}`}
              onClick={(e) => {
                e.stopPropagation();
                onSelect({ kind: "platform", id: p.id });
              }}
            >
              <title>
                ホーム{p.group ? ` ${p.group}` : ""}（有効長 {Math.round(p.effective_len_m)} m）
              </title>
            </rect>
            <text x={r.x + r.w / 2} y={r.y + r.h - 3} textAnchor="middle" className="kr-sch-plabel">
              有効長 {Math.round(p.effective_len_m)}m
            </text>
          </g>
        );
      })}
      {L.segs.map((s) => {
        const t = trackById.get(s.id);
        const pts = s.points.map(([x, l]) => `${sx(x)},${sy(l)}`).join(" ");
        const sel = isSel("track", s.id);
        const lane = bodyLane(s.points);
        const xs = s.points.map((p) => p[0]);
        const mid = (Math.min(...xs) + Math.max(...xs)) / 2;
        return (
          <g key={`s${s.id}`}>
            <polyline
              points={pts}
              fill="none"
              stroke={sel ? "#e67e22" : (CLASS_COLOR[t?.class ?? "main"] ?? "#1f4e79")}
              strokeWidth={sel ? 5 : 3}
              strokeLinecap="round"
              strokeLinejoin="round"
            />
            {/* クリックしやすい太い透明の線 */}
            <polyline
              points={pts}
              fill="none"
              stroke="transparent"
              strokeWidth={14}
              data-testid={`track-${s.id}`}
              style={{ cursor: "pointer" }}
              onClick={(e) => {
                e.stopPropagation();
                onSelect({ kind: "track", id: s.id });
              }}
            >
              <title>{t ? `${trackName(t)}（${Math.round(t.length_m)} m）` : `線路 ${s.id}`}</title>
            </polyline>
            {t ? (
              <text x={sx(mid)} y={sy(lane) + 15} textAnchor="middle" className="kr-sch-label">
                {trackName(t)}
              </text>
            ) : null}
          </g>
        );
      })}
      {L.switches.map((w) => {
        const info = detail.switches.find((x) => x.node === w.id);
        return (
          <g
            key={`w${w.id}`}
            data-testid={`switch-${w.id}`}
            style={{ cursor: info ? "pointer" : "default" }}
            onClick={(e) => {
              e.stopPropagation();
              if (info) onSelect({ kind: "switch", id: w.id });
            }}
          >
            <circle
              cx={sx(w.x)}
              cy={sy(w.lane)}
              r={isSel("switch", w.id) ? 8 : 6}
              className={info ? "kr-sch-switch" : "kr-sch-crossing"}
            />
            {info ? (
              <text x={sx(w.x)} y={sy(w.lane) - 10} textAnchor="middle" className="kr-sch-label">
                {info.info.number}番
              </text>
            ) : null}
          </g>
        );
      })}
    </svg>
  );
}

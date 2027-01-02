// 配線図（模式図、T-201）：駅の線路を、駅の軸に沿った距離（横）と線間の段（縦）で描く。
// 線路網と同じ線路を表示するだけで、独自の線路は持たない（STN-016）。
// 設計の Konva の代わりに SVG で描く（画面のテストと E2E で要素を直接扱えるため）。
// 信号機・軌道回路の継目（T-207・T-208）も、線路の a 端からの距離を同じ比例で横位置に直して描く。
// 選んだ進路（T-209）は太線、過走余裕は破線、競合する進路は半透明の赤で重ねる（STN-011）。
// trace: T-201, T-202, T-203, T-207, T-208, T-209
import type { MouseEvent } from "react";
import type {
  PlatformView,
  SchematicSeg,
  SignallingView,
  StationDetail,
  FacilityView,
  TrackSpan,
} from "../ipc";
import { trackName } from "./labels";
import type { RouteMarks } from "./RoutePanel";
import { SIGNAL_COLOR } from "./SignalPanel";

export type Pick =
  | { kind: "track"; id: number }
  | { kind: "switch"; id: number }
  | { kind: "platform"; id: number }
  | { kind: "signal"; id: number }
  | { kind: "joint"; id: number }
  | { kind: "route"; id: number };

type Props = {
  /** 荷役区間・コンテナホーム（FT-401） */
  facilities?: FacilityView | null;
  detail: StationDetail;
  selected: Pick | null;
  onSelect: (p: Pick | null) => void;
  /** 信号設備（あれば継目・信号機を描く） */
  signalling?: SignallingView | null;
  /** 軌道回路を色分けする */
  showTvd?: boolean;
  /** 渡すと、線路をクリックしたときに選ぶ代わりに、その位置に継目を足す */
  onAddJoint?: (segment: number, atM: number) => void;
  /** 選んだ進路と、競合する進路 */
  routeMarks?: RouteMarks | null;
};

/** 軌道回路の色（番号で回す） */
const TVD_COLORS = [
  "#e74c3c",
  "#3498db",
  "#2ecc71",
  "#f39c12",
  "#9b59b6",
  "#1abc9c",
  "#d35400",
  "#34495e",
];

/** 折れ線（配線図の座標）の横位置 x での段（間は直線で補う） */
export function laneAt(points: [number, number][], x: number): number {
  for (let i = 0; i + 1 < points.length; i++) {
    const [x0, l0] = points[i]!;
    const [x1, l1] = points[i + 1]!;
    if (x >= Math.min(x0, x1) && x <= Math.max(x0, x1) && x1 !== x0) {
      return l0 + ((l1 - l0) * (x - x0)) / (x1 - x0);
    }
  }
  const first = points[0];
  const last = points[points.length - 1];
  if (!first || !last) return 0;
  return Math.abs(x - first[0]) <= Math.abs(x - last[0]) ? first[1] : last[1];
}

/** 線路の a 端からの距離 → 配線図の横位置（線路の両端の間で比例。ホームと同じ） */
export function xOnSeg(seg: SchematicSeg, lengthM: number, atM: number): number {
  const x0 = seg.points[0]?.[0] ?? 0;
  const x1 = seg.points[seg.points.length - 1]?.[0] ?? x0;
  return x0 + ((x1 - x0) * atM) / Math.max(lengthM, 1);
}

/** 配線図の横位置 → 線路の a 端からの距離（線路の中に収める） */
export function atOnSeg(seg: SchematicSeg, lengthM: number, x: number): number {
  const x0 = seg.points[0]?.[0] ?? 0;
  const x1 = seg.points[seg.points.length - 1]?.[0] ?? x0;
  if (x1 === x0) return 0;
  const t = (x - x0) / (x1 - x0);
  return Math.min(Math.max(t, 0), 1) * lengthM;
}

/** 折れ線のうち横位置 xa〜xb の部分 */
function clip(points: [number, number][], xa: number, xb: number): [number, number][] {
  const lo = Math.min(xa, xb);
  const hi = Math.max(xa, xb);
  const inner = points.filter(([x]) => x > lo && x < hi);
  const fwd = (points[points.length - 1]?.[0] ?? 0) >= (points[0]?.[0] ?? 0);
  const body = [
    [lo, laneAt(points, lo)] as [number, number],
    ...inner,
    [hi, laneAt(points, hi)] as [number, number],
  ];
  body.sort((a, b) => (fwd ? a[0] - b[0] : b[0] - a[0]));
  return body;
}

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

export function Schematic({
  detail,
  selected,
  onSelect,
  signalling,
  showTvd,
  onAddJoint,
  routeMarks,
  facilities,
}: Props) {
  const L = detail.layout;
  const span = Math.max(L.x_max - L.x_min, 1);
  const lanes = L.lane_max - L.lane_min;
  const H = PAD_Y * 2 + Math.max(lanes, 1) * LANE_PX;
  const sx = (x: number) => PAD_X + ((W - 2 * PAD_X) * (x - L.x_min)) / span;
  const sy = (lane: number) => PAD_Y + (L.lane_max - lane) * LANE_PX;
  const isSel = (k: Pick["kind"], id: number) => selected?.kind === k && selected.id === id;
  const trackById = new Map(detail.tracks.map((t) => [t.id, t]));
  const segById = new Map(L.segs.map((s) => [s.id, s]));
  const unsx = (px: number) => L.x_min + ((px - PAD_X) * span) / (W - 2 * PAD_X);
  /** 線路の上の点（画面座標）と、a→b が画面の右向きか */
  const posOn = (segment: number, atM: number): { x: number; y: number; right: boolean } | null => {
    const seg = segById.get(segment);
    const t = trackById.get(segment);
    if (!seg || !t || seg.points.length < 2) return null;
    const x = xOnSeg(seg, t.length_m, atM);
    const x0 = seg.points[0]![0];
    const x1 = seg.points[seg.points.length - 1]![0];
    return { x: sx(x), y: sy(laneAt(seg.points, x)), right: x1 >= x0 };
  };
  /** 線路の一部（a 端からの from〜to）の折れ線（画面座標） */
  const spanPoints = (segment: number, fromM: number, toM: number): string | null => {
    const seg = segById.get(segment);
    const t = trackById.get(segment);
    if (!seg || !t) return null;
    return clip(seg.points, xOnSeg(seg, t.length_m, fromM), xOnSeg(seg, t.length_m, toM))
      .map(([x, l]) => `${sx(x)},${sy(l)}`)
      .join(" ");
  };
  /** クリックした位置（画面の横位置）。SVG の座標変換が使えなければ clientX をそのまま使う */
  const clickX = (e: MouseEvent<SVGElement>) => {
    const svg = e.currentTarget.ownerSVGElement;
    const ctm = svg?.getScreenCTM?.();
    if (svg && ctm && typeof svg.createSVGPoint === "function") {
      const p = svg.createSVGPoint();
      p.x = e.clientX;
      p.y = e.clientY;
      return p.matrixTransform(ctm.inverse()).x;
    }
    return e.clientX;
  };

  /** 荷役区間（橙）・コンテナホーム（緑）の帯（FT-401） */
  const bands = (facilities?.spots ?? [])
    .map((x) => ({
      kind: "spot",
      id: x.id,
      title: `荷役区間「${x.name}」`,
      spans: [x as TrackSpan],
    }))
    .concat(
      (facilities?.docks ?? []).map((x) => ({
        kind: "dock",
        id: x.id,
        title: `コンテナホーム「${x.name}」`,
        spans: x.tracks,
      })),
    )
    .flatMap((b) =>
      b.spans.map((t, k) => ({ ...b, key: k, points: spanPoints(t.segment, t.from_m, t.to_m) })),
    );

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
      {bands.map((b) =>
        b.points ? (
          <polyline
            key={`f${b.kind}${b.id}-${b.key}`}
            data-testid={`facility-${b.kind}-${b.id}`}
            points={b.points}
            fill="none"
            stroke={b.kind === "spot" ? "#e67e22" : "#16a085"}
            strokeOpacity={0.4}
            strokeWidth={16}
          >
            <title>{b.title}</title>
          </polyline>
        ) : null,
      )}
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
            {showTvd && signalling && t
              ? signalling.tvds.flatMap((tv) =>
                  tv.pieces
                    .filter((p) => p.segment === s.id)
                    .map((p, k) => (
                      <polyline
                        key={`tvd${tv.index}-${k}`}
                        className="kr-sch-tvd"
                        data-testid={`tvd-${tv.index}`}
                        points={clip(
                          s.points,
                          xOnSeg(s, t.length_m, p.from_m),
                          xOnSeg(s, t.length_m, p.to_m),
                        )
                          .map(([x, l]) => `${sx(x)},${sy(l)}`)
                          .join(" ")}
                        fill="none"
                        stroke={TVD_COLORS[tv.index % TVD_COLORS.length]}
                        strokeWidth={7}
                        strokeOpacity={0.45}
                      >
                        <title>
                          軌道回路 {tv.name}（{Math.round(tv.length_m)} m）
                        </title>
                      </polyline>
                    )),
                )
              : null}
            {/* クリックしやすい太い透明の線 */}
            <polyline
              points={pts}
              fill="none"
              stroke="transparent"
              strokeWidth={14}
              data-testid={`track-${s.id}`}
              style={{ cursor: onAddJoint ? "crosshair" : "pointer" }}
              onClick={(e) => {
                e.stopPropagation();
                if (onAddJoint && t) {
                  onAddJoint(s.id, atOnSeg(s, t.length_m, unsx(clickX(e))));
                } else {
                  onSelect({ kind: "track", id: s.id });
                }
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
      {routeMarks
        ? (
            [
              ["conflict", routeMarks.conflicts],
              ["path", routeMarks.path],
              ["overlap", routeMarks.overlap],
            ] as const
          ).flatMap(([kind, spans]) =>
            spans.map((sp, k) => {
              const pts = spanPoints(sp.segment, sp.from_m, sp.to_m);
              return pts ? (
                <polyline
                  key={`rt-${kind}-${k}`}
                  data-testid={`route-${kind}`}
                  className={`kr-sch-route is-${kind}`}
                  points={pts}
                  fill="none"
                  stroke={kind === "conflict" ? "#e74c3c" : "#e67e22"}
                  strokeOpacity={kind === "conflict" ? 0.35 : 0.9}
                  strokeWidth={kind === "conflict" ? 9 : 6}
                  strokeDasharray={kind === "overlap" ? "6 4" : undefined}
                  strokeLinecap="round"
                />
              ) : null;
            }),
          )
        : null}
      {signalling
        ? signalling.joints.map((j) => {
            const p = posOn(j.segment, j.at_m);
            if (!p) return null;
            const sel = isSel("joint", j.id);
            return (
              <line
                key={`j${j.id}`}
                data-testid={`joint-${j.id}`}
                className={`kr-sch-joint${sel ? " is-selected" : ""}`}
                x1={p.x}
                x2={p.x}
                y1={p.y - 8}
                y2={p.y + 8}
                strokeWidth={sel ? 4 : 2}
                style={{ cursor: "pointer" }}
                onClick={(e) => {
                  e.stopPropagation();
                  onSelect({ kind: "joint", id: j.id });
                }}
              >
                <title>
                  継目（線路 {j.segment} の {Math.round(j.at_m)} m）
                </title>
              </line>
            );
          })
        : null}
      {signalling
        ? signalling.signals.map((g) => {
            const p = posOn(g.segment, g.at_m);
            if (!p) return null;
            // 列車の進む向き（画面の右なら +1）。信号機は進む向きの左（画面では右向きなら上）に描く
            const dx = (g.dir === "ab") === p.right ? 1 : -1;
            const y = p.y - dx * 14;
            const sel = isSel("signal", g.id);
            const r = sel ? 7 : 5;
            return (
              <g
                key={`g${g.id}`}
                data-testid={`signal-${g.id}`}
                className={`kr-sch-signal${sel ? " is-selected" : ""}`}
                style={{ cursor: "pointer" }}
                onClick={(e) => {
                  e.stopPropagation();
                  onSelect({ kind: "signal", id: g.id });
                }}
              >
                <line x1={p.x} x2={p.x} y1={p.y} y2={y} stroke="#555" strokeWidth={1} />
                <circle
                  cx={p.x}
                  cy={y}
                  r={r}
                  fill={SIGNAL_COLOR[g.kind] ?? "#555"}
                  stroke={sel ? "#e67e22" : "#fff"}
                  strokeWidth={sel ? 3 : 1.5}
                />
                <polygon
                  points={`${p.x + dx * (r + 2)},${y - 4} ${p.x + dx * (r + 8)},${y} ${p.x + dx * (r + 2)},${y + 4}`}
                  fill="#555"
                />
                <title>
                  {g.name}（{g.kind_label}・{g.aspects}現示）
                </title>
              </g>
            );
          })
        : null}
    </svg>
  );
}

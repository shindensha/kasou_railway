// 運転曲線グラフ（T-305、RUN-002・RUN-006、05章 §6）：距離-速度・時間-速度・時間-距離をタブで切り替える。
// 距離-速度には制限速度（列車長を考慮）、力行・定速・惰行・制動の色分け、停車の区切り、下段に縦断図。
// 比較：最大3案を重ね、区間の所要時分と差を表にする。ホイールで拡大、ドラッグで移動、ダブルクリックで元に戻す。
// trace: T-304, T-305
import { useState, type PointerEvent, type WheelEvent } from "react";
import type { ProfilePoint, RunView } from "../ipc";
import { fmtDuration } from "./format";

const W = 900;
const H = 190;
const ELEV_H = 46;
const PAD = { l: 44, r: 10, t: 8, b: 20 };
/** 1本の線に描く点の上限（長い区間は間引く） */
const MAX_POINTS = 1500;
/** 比較できる案の数 */
export const MAX_COMPARE = 3;

const PHASE_COLOR: Record<string, string> = {
  Power: "#1f4e79",
  Cruise: "#3b7d3b",
  Coast: "#a07800",
  Brake: "#b03030",
};
/** 比較の案の色 */
const COMPARE_COLOR = ["#8e44ad", "#16a085", "#d35400"];

export type Tab = "ds" | "ts" | "tl";
const TABS: [Tab, string][] = [
  ["ds", "距離-速度"],
  ["ts", "時間-速度"],
  ["tl", "時間-距離"],
];

/** 点を間引く（最初・最後と、状態が変わる点は残す） */
export function thin(pts: ProfilePoint[], max = MAX_POINTS): ProfilePoint[] {
  if (pts.length <= max) return pts;
  const k = Math.ceil(pts.length / max);
  return pts.filter(
    (p, i) => i === 0 || i === pts.length - 1 || i % k === 0 || p.phase !== pts[i - 1]!.phase,
  );
}

/** 勾配（‰）を距離で積んだ高さ（m、起点 0） */
export function elevation(pts: ProfilePoint[]): number[] {
  const z = [0];
  for (let i = 1; i < pts.length; i++) {
    const a = pts[i - 1]!;
    const b = pts[i]!;
    z.push(z[i - 1]! + ((a.grade_permil + b.grade_permil) / 2) * ((b.s_m - a.s_m) / 1000));
  }
  return z;
}

/** 案の名前 */
export function runLabel(r: RunView): string {
  return `${r.consist_name}（${r.line_name}）`;
}

/** 区間の所要時分（停車を除く）の比較表の行 */
export function compareRows(runs: RunView[]): { label: string; times: (number | null)[] }[] {
  const base = runs[0];
  if (!base) return [];
  const same = runs.every(
    (r) =>
      r.result.sections.length === base.result.sections.length &&
      r.result.sections.every(
        (s, i) =>
          Math.abs(s.from_m - base.result.sections[i]!.from_m) < 1 &&
          Math.abs(s.to_m - base.result.sections[i]!.to_m) < 1,
      ),
  );
  const rows: { label: string; times: (number | null)[] }[] = [];
  if (same && base.result.sections.length > 1) {
    base.result.sections.forEach((s, i) => {
      rows.push({
        label: `${(s.from_m / 1000).toFixed(1)}〜${(s.to_m / 1000).toFixed(1)} km`,
        times: runs.map((r) => r.result.sections[i]!.run_ms),
      });
    });
  }
  rows.push({ label: "全体", times: runs.map((r) => r.result.total_ms) });
  return rows;
}

type Props = {
  run: RunView | null;
  /** 比較に残した案（最大3） */
  compare?: RunView[];
  onPin?: () => void;
  onUnpin?: (i: number) => void;
};

type Range = { lo: number; hi: number } | null;

export function RunChart({ run, compare = [], onPin, onUnpin }: Props) {
  const [tab, setTab] = useState<Tab>("ds");
  const [range, setRange] = useState<Range>(null);
  const [drag, setDrag] = useState<{ x: number; lo: number; hi: number } | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  if (!run || run.result.profile.length < 2) {
    return (
      <p className="kr-muted" data-testid="run-chart-empty">
        走行計算をすると、ここに運転曲線（距離-速度・時間-速度・時間-距離）を表示します。
      </p>
    );
  }
  const series = [run, ...compare];
  const timeAxis = tab !== "ds";
  const xOf = (p: ProfilePoint) => (timeAxis ? p.t_s : p.s_m);
  const yOf = (p: ProfilePoint) => (tab === "tl" ? p.s_m / 1000 : p.v_kmh);
  const fullHi = Math.max(
    1,
    ...series.map((r) => xOf(r.result.profile[r.result.profile.length - 1]!)),
  );
  const lo = range && range.lo < fullHi ? range.lo : 0;
  const hi = range && range.lo < fullHi ? Math.min(range.hi, fullHi) : fullHi;
  const ytop =
    tab === "tl"
      ? Math.max(1, Math.ceil(Math.max(...series.map((r) => r.result.length_m)) / 1000))
      : Math.max(
          20,
          Math.ceil(
            Math.max(
              ...series.flatMap((r) => r.result.profile.map((p) => Math.max(p.v_kmh, p.vmax_kmh))),
            ) / 20,
          ) * 20,
        );
  const plotW = W - PAD.l - PAD.r;
  const x = (v: number) => PAD.l + (plotW * (v - lo)) / Math.max(hi - lo, 1e-9);
  const y = (v: number) => H - PAD.b - ((H - PAD.t - PAD.b) * v) / ytop;
  const svgX = (e: { clientX: number; currentTarget: SVGSVGElement }) => {
    const svg = e.currentTarget;
    const ctm = svg.getScreenCTM?.();
    if (ctm && typeof svg.createSVGPoint === "function") {
      const p = svg.createSVGPoint();
      p.x = e.clientX;
      p.y = 0;
      return p.matrixTransform(ctm.inverse()).x;
    }
    return e.clientX;
  };
  const toDomain = (px: number) => lo + ((px - PAD.l) * (hi - lo)) / plotW;
  const onWheel = (e: WheelEvent<SVGSVGElement>) => {
    const c = Math.min(Math.max(toDomain(svgX(e)), lo), hi);
    const f = e.deltaY > 0 ? 1.25 : 0.8;
    const nlo = Math.max(0, c - (c - lo) * f);
    const nhi = Math.min(fullHi, c + (hi - c) * f);
    if (nhi - nlo >= fullHi * 0.002)
      setRange(nhi - nlo >= fullHi * 0.999 ? null : { lo: nlo, hi: nhi });
  };
  const onDown = (e: PointerEvent<SVGSVGElement>) => {
    e.preventDefault();
    setDrag({ x: svgX(e), lo, hi });
  };
  const onMove = (e: PointerEvent<SVGSVGElement>) => {
    const px = svgX(e);
    setHover(toDomain(px));
    if (!drag) return;
    const d = ((px - drag.x) * (drag.hi - drag.lo)) / plotW;
    const w = drag.hi - drag.lo;
    const nlo = Math.min(Math.max(drag.lo - d, 0), fullHi - w);
    setRange(w >= fullHi * 0.999 ? null : { lo: nlo, hi: nlo + w });
  };
  // 目盛り
  const yticks: number[] = [];
  const ystep = tab === "tl" ? Math.max(1, Math.ceil(ytop / 6)) : 20;
  for (let v = 0; v <= ytop; v += ystep) yticks.push(v);
  const span = hi - lo;
  const xstep = timeAxis
    ? span > 7200
      ? 1800
      : span > 1800
        ? 600
        : span > 600
          ? 120
          : span > 120
            ? 30
            : 10
    : span > 20000
      ? 5000
      : span > 5000
        ? 1000
        : span > 1000
          ? 500
          : 100;
  const xticks: number[] = [];
  for (let v = Math.ceil(lo / xstep) * xstep; v <= hi; v += xstep) xticks.push(v);
  const xlabel = (v: number) =>
    timeAxis
      ? `${Math.floor(v / 60)}:${String(Math.round(v % 60)).padStart(2, "0")}`
      : `${v / 1000}km`;
  const visible = (pts: ProfilePoint[]) => {
    const t = thin(
      pts.filter((p, i) => {
        const a = xOf(p);
        const prev = pts[i - 1];
        const next = pts[i + 1];
        return (
          (a >= lo && a <= hi) ||
          (next && xOf(next) >= lo && a < lo) ||
          (prev && xOf(prev) <= hi && a > hi)
        );
      }),
    );
    return t;
  };
  const cur = visible(run.result.profile);
  // 現在の案：状態の色で描く（距離-速度・時間-速度）。時間-距離は1色
  const segs = cur.slice(1).map((p, i) => {
    const a = cur[i]!;
    return (
      <line
        key={i}
        x1={x(xOf(a))}
        y1={y(yOf(a))}
        x2={x(xOf(p))}
        y2={y(yOf(p))}
        stroke={tab === "tl" ? "#1f4e79" : (PHASE_COLOR[a.phase] ?? "#1f4e79")}
        strokeWidth={2}
      />
    );
  });
  const limit = tab === "ds" ? cur.map((p) => `${x(p.s_m)},${y(p.vmax_kmh)}`).join(" ") : "";
  const others = compare.map((r, k) => (
    <polyline
      key={`c${k}`}
      data-testid={`run-compare-${k}`}
      points={visible(r.result.profile)
        .map((p) => `${x(xOf(p))},${y(yOf(p))}`)
        .join(" ")}
      fill="none"
      stroke={COMPARE_COLOR[k % COMPARE_COLOR.length]}
      strokeWidth={1.5}
      strokeDasharray="5 3"
    />
  ));
  // 停車の区切り（距離-速度）
  const stops = tab === "ds" ? run.result.sections.slice(0, -1).map((s) => s.to_m) : [];
  // 縦断図（距離-速度の下段）
  const z = elevation(run.result.profile);
  const zmin = Math.min(...z);
  const zmax = Math.max(...z, zmin + 1);
  const ez = (v: number) => ELEV_H - 4 - ((ELEV_H - 10) * (v - zmin)) / (zmax - zmin);
  const elevPts = run.result.profile
    .map((p, i) => [p.s_m, z[i]!] as const)
    .filter(
      ([s], i, a) =>
        (s >= lo && s <= hi) ||
        (a[i + 1] && a[i + 1]![0] >= lo && s < lo) ||
        (a[i - 1] && a[i - 1]![0] <= hi && s > hi),
    );
  // 読み取り（カーソルの位置の値）
  const readout = (() => {
    if (hover === null || hover < lo || hover > hi) return null;
    const pts = run.result.profile;
    const found = pts.findIndex((p) => xOf(p) >= hover);
    const idx = found < 0 ? pts.length - 1 : found;
    const p = pts[idx]!;
    return { px: x(hover), p };
  })();
  const rows = compareRows(series);
  return (
    <figure className="kr-runchart" aria-label="運転曲線" data-testid="run-chart">
      <div className="kr-row" role="tablist" aria-label="グラフの種類">
        {TABS.map(([t, l]) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={tab === t}
            className={tab === t ? "is-active" : ""}
            onClick={() => {
              setTab(t);
              setRange(null);
            }}
          >
            {l}
          </button>
        ))}
        {onPin ? (
          <button type="button" disabled={compare.length >= MAX_COMPARE} onClick={onPin}>
            比較に残す（{compare.length}／{MAX_COMPARE}）
          </button>
        ) : null}
        {range ? (
          <button type="button" onClick={() => setRange(null)}>
            全体を表示
          </button>
        ) : null}
      </div>
      <svg
        viewBox={`0 0 ${W} ${H}`}
        role="img"
        aria-label={TABS.find((t) => t[0] === tab)![1] + "のグラフ"}
        data-testid={`run-chart-${tab}`}
        onWheel={onWheel}
        onPointerDown={onDown}
        onPointerMove={onMove}
        onPointerUp={() => setDrag(null)}
        onPointerLeave={() => {
          setDrag(null);
          setHover(null);
        }}
        onDoubleClick={() => setRange(null)}
        style={{ touchAction: "none", cursor: drag ? "grabbing" : "crosshair" }}
      >
        <defs>
          <clipPath id="kr-run-clip">
            <rect x={PAD.l} y={PAD.t} width={plotW} height={H - PAD.t - PAD.b} />
          </clipPath>
        </defs>
        {yticks.map((v) => (
          <g key={`y${v}`}>
            <line x1={PAD.l} x2={W - PAD.r} y1={y(v)} y2={y(v)} stroke="#e2e6ea" />
            <text x={PAD.l - 4} y={y(v) + 4} textAnchor="end" fontSize="10">
              {v}
            </text>
          </g>
        ))}
        {xticks.map((v) => (
          <text key={`x${v}`} x={x(v)} y={H - 4} textAnchor="middle" fontSize="10">
            {xlabel(v)}
          </text>
        ))}
        <g clipPath="url(#kr-run-clip)">
          {stops.map((s, i) => (
            <line
              key={`s${i}`}
              data-testid="run-stop"
              x1={x(s)}
              x2={x(s)}
              y1={PAD.t}
              y2={H - PAD.b}
              stroke="#888"
              strokeDasharray="2 3"
            />
          ))}
          {limit ? (
            <polyline points={limit} fill="none" stroke="#999" strokeDasharray="4 3" />
          ) : null}
          {others}
          {segs}
          {readout ? (
            <line
              x1={readout.px}
              x2={readout.px}
              y1={PAD.t}
              y2={H - PAD.b}
              stroke="#555"
              strokeWidth={0.5}
            />
          ) : null}
        </g>
      </svg>
      {tab === "ds" ? (
        <svg
          viewBox={`0 0 ${W} ${ELEV_H}`}
          role="img"
          aria-label="縦断図"
          data-testid="run-elevation"
        >
          <defs>
            <clipPath id="kr-elev-clip">
              <rect x={PAD.l} y={0} width={plotW} height={ELEV_H} />
            </clipPath>
          </defs>
          <g clipPath="url(#kr-elev-clip)">
            <polyline
              points={elevPts.map(([s, h]) => `${x(s)},${ez(h)}`).join(" ")}
              fill="none"
              stroke="#7f6a4f"
              strokeWidth={1.5}
            />
          </g>
          <text x={PAD.l - 4} y={12} textAnchor="end" fontSize="9">
            {Math.round(zmax)}m
          </text>
          <text x={PAD.l - 4} y={ELEV_H - 4} textAnchor="end" fontSize="9">
            {Math.round(zmin)}m
          </text>
        </svg>
      ) : null}
      <figcaption className="kr-small">
        {readout ? (
          <span data-testid="run-readout">
            {(readout.p.s_m / 1000).toFixed(2)} km・{fmtDuration(readout.p.t_s * 1000)}・
            {readout.p.v_kmh.toFixed(0)} km/h（制限 {readout.p.vmax_kmh.toFixed(0)}）・
            {readout.p.grade_permil.toFixed(1)}‰
            <br />
          </span>
        ) : null}
        {tab === "tl" ? "距離（km）" : "速度（km/h）"}：
        {tab !== "tl" ? (
          <>
            <span style={{ color: PHASE_COLOR.Power }}>力行</span>・
            <span style={{ color: PHASE_COLOR.Cruise }}>定速</span>・
            <span style={{ color: PHASE_COLOR.Coast }}>惰行</span>・
            <span style={{ color: PHASE_COLOR.Brake }}>制動</span>
            {tab === "ds" ? "、点線は制限速度（列車長を考慮）、細い点線は停車、下段は縦断図" : ""}
          </>
        ) : (
          runLabel(run)
        )}
        。ホイールで拡大、ドラッグで移動、ダブルクリックで全体。
      </figcaption>
      {compare.length > 0 ? (
        <table className="kr-table" aria-label="比較">
          <thead>
            <tr>
              <th>区間</th>
              <th>{runLabel(run)}（今の案）</th>
              {compare.map((r, k) => (
                <th key={k} style={{ color: COMPARE_COLOR[k % COMPARE_COLOR.length] }}>
                  {runLabel(r)}{" "}
                  {onUnpin ? (
                    <button
                      type="button"
                      aria-label={`比較 ${k + 1} を外す`}
                      onClick={() => onUnpin(k)}
                    >
                      ×
                    </button>
                  ) : null}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.label}>
                <td>{row.label}</td>
                {row.times.map((t, k) => {
                  const base = row.times[0];
                  const diff =
                    k > 0 && t !== null && base !== null && base !== undefined
                      ? (t - base) / 1000
                      : null;
                  return (
                    <td key={k}>
                      {t === null ? "—" : fmtDuration(t)}
                      {diff !== null ? (
                        <span className="kr-small">
                          （{diff >= 0 ? "+" : "−"}
                          {Math.abs(Math.round(diff))} 秒）
                        </span>
                      ) : null}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      ) : null}
    </figure>
  );
}

// 縦断図（下ドック、T-106〜T-110）。地表・計画高・VIP・構造物・制限速度を1枚に描く。
// trace: T-106, T-108, T-110
import { useLayoutEffect, useRef, useState } from "react";
import type { ProfileView, RangeInput, VipInput } from "../ipc";
import { STRUCTURE_COLORS, dragVip, makeScale, niceTicks, pathD } from "./profileChart";

/** 手動で指定できる構造物（取付けは自動判定だけ） */
export const STRUCTURE_CHOICES: readonly [string, string][] = [
  ["tunnel", "トンネル"],
  ["bridge", "橋梁"],
  ["viaduct", "高架橋"],
  ["embankment", "盛土"],
  ["cut", "切土"],
  ["at_grade", "地平"],
];

export interface ProfilePanelProps {
  view: ProfileView | null;
  busy: boolean;
  error: string | null;
  lineClass: "main" | "submain" | "siding";
  relaxed: boolean;
  edited: boolean;
  onClass: (c: "main" | "submain" | "siding") => void;
  onRelaxed: (on: boolean) => void;
  onReset: () => void;
  /** 建設費モード（T-114） */
  costMode: boolean;
  canSetCost: boolean;
  onCostMode: (on: boolean) => void;
  /** VIP をドラッグで動かしたとき（T-106） */
  onVipsChange?: (vips: VipInput[]) => void;
  /** 縦断図で区間を選んで、手動の構造物（kind）か速度制限（v_kmh）を足したとき（T-108・T-110） */
  onAddRange?: (r: RangeInput) => void;
}

const BAND = 13;

export function ProfilePanel(p: ProfilePanelProps) {
  const box = useRef<HTMLDivElement | null>(null);
  const [size, setSize] = useState({ w: 800, h: 110 });
  useLayoutEffect(() => {
    const el = box.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() =>
      setSize({
        w: Math.max(200, el.clientWidth),
        h: Math.max(60, el.clientHeight),
      }),
    );
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const v = p.view;
  const errors = v ? v.violations.filter((x) => x.error).length : 0;
  const [sel, setSel] = useState<{ from: number; to: number } | null>(null);
  const [kind, setKind] = useState("viaduct");
  const [kmh, setKmh] = useState("45");
  const add = () => {
    if (!sel || !p.onAddRange) return;
    if (kind === "speed") {
      const n = Number(kmh);
      if (!(n >= 5 && n <= 360)) return;
      p.onAddRange({ from_m: sel.from, to_m: sel.to, v_kmh: n, kind: null });
    } else {
      p.onAddRange({ from_m: sel.from, to_m: sel.to, kind, v_kmh: null });
    }
    setSel(null);
  };
  return (
    <div className="kr-profile" aria-label="縦断図">
      <div className="kr-profile-bar">
        <strong>縦断</strong>
        <label>
          線種{" "}
          <select
            aria-label="線種"
            value={p.lineClass}
            onChange={(e) => p.onClass(e.target.value as ProfilePanelProps["lineClass"])}
          >
            <option value="main">本線</option>
            <option value="submain">副本線</option>
            <option value="siding">側線</option>
          </select>
        </label>
        <label title="制約を超えても確定できるようにします（評価画面に記録されます）">
          <input
            type="checkbox"
            checked={p.relaxed}
            onChange={(e) => p.onRelaxed(e.target.checked)}
          />{" "}
          制約無視
        </label>
        <label
          title={
            p.canSetCost
              ? "建設費を評価指標として表示します（プロジェクト設定、元に戻せます）"
              : "プロジェクトを開くと設定できます"
          }
        >
          <input
            type="checkbox"
            checked={p.costMode}
            disabled={!p.canSetCost}
            onChange={(e) => p.onCostMode(e.target.checked)}
          />{" "}
          建設費
        </label>
        <button type="button" disabled={!p.edited} onClick={p.onReset}>
          地表から作り直す
        </button>
        {v ? (
          <span className={v.can_commit ? "ok" : "ng"} data-testid="profile-status">
            {v.can_commit ? "確定できます" : `確定できません（エラー ${errors} 件）`}
          </span>
        ) : null}
        {v?.cost ? <span data-testid="cost-total">建設費 {v.cost.total.toFixed(1)}</span> : null}
        {p.busy ? <span className="kr-muted">計算中…</span> : null}
        {p.error ? <span className="ng">{p.error}</span> : null}
        {sel && p.onAddRange ? (
          <span className="kr-range-form" data-testid="range-form">
            区間 {sel.from.toFixed(0)}〜{sel.to.toFixed(0)}m：
            <select aria-label="指定の種類" value={kind} onChange={(e) => setKind(e.target.value)}>
              {STRUCTURE_CHOICES.map(([k, l]) => (
                <option key={k} value={k}>
                  {l}
                </option>
              ))}
              <option value="speed">速度制限</option>
            </select>
            {kind === "speed" ? (
              <input
                aria-label="制限速度"
                className="kr-radius"
                value={kmh}
                onChange={(e) => setKmh(e.target.value)}
              />
            ) : null}
            {kind === "speed" ? "km/h" : null}
            <button type="button" onClick={add}>
              追加
            </button>
            <button type="button" aria-label="区間の選択をやめる" onClick={() => setSel(null)}>
              ×
            </button>
          </span>
        ) : p.onAddRange && v ? (
          <span className="kr-muted">
            縦断図を横にドラッグすると区間を選べます。VIP（白丸）はドラッグで動かせます
          </span>
        ) : null}
      </div>
      <div ref={box} className="kr-profile-chart">
        {v ? (
          <Chart
            v={v}
            w={size.w}
            h={size.h}
            sel={sel}
            onSel={p.onAddRange ? setSel : undefined}
            onVips={p.onVipsChange}
          />
        ) : (
          <p className="kr-muted">IP を2つ以上置くと縦断図が出ます。</p>
        )}
      </div>
    </div>
  );
}

interface ChartProps {
  v: ProfileView;
  w: number;
  h: number;
  sel: { from: number; to: number } | null;
  onSel?: (s: { from: number; to: number } | null) => void;
  onVips?: (vips: VipInput[]) => void;
}

function Chart({ v, w, h, sel, onSel, onVips }: ChartProps) {
  const svg = useRef<SVGSVGElement | null>(null);
  // ドラッグ中の VIP（離すまでは画面だけで動かす）と、区間の選択の始点
  const [drag, setDrag] = useState<{ index: number; vips: VipInput[] } | null>(null);
  const [anchor, setAnchor] = useState<number | null>(null);
  const [cursor, setCursor] = useState<number | null>(null);
  const local = (e: React.PointerEvent) => {
    const r = svg.current?.getBoundingClientRect();
    return r ? [e.clientX - r.left, e.clientY - r.top] : [0, 0];
  };
  // 下に構造物と制限速度の帯を2本置き、残りを縦断に使う
  const H = Math.max(30, h - 2 * BAND - 4);
  const zs = [
    ...v.ground.map((g) => g[1]).filter((z): z is number => z !== null),
    ...v.rail.map((r) => r[1]),
    ...v.crossings.map((c) => c.z_other),
  ];
  const sc = makeScale(v.total_len_m, zs, w, H);
  const yTicks = niceTicks(sc.zMin, sc.zMax, H > 70 ? 3 : 2);
  const vips = drag?.vips ?? v.vips;
  const clampS = (s: number) => Math.max(0, Math.min(v.total_len_m, s));
  const onDown = (e: React.PointerEvent) => {
    if (!onSel || e.button !== 0) return;
    const [x] = local(e);
    setAnchor(clampS(sc.sAt(x ?? 0)));
    setCursor(clampS(sc.sAt(x ?? 0)));
    (e.currentTarget as Element).setPointerCapture?.(e.pointerId);
  };
  const onMove = (e: React.PointerEvent) => {
    const [x, y] = local(e);
    if (drag) {
      setDrag({
        index: drag.index,
        vips: dragVip(drag.vips, drag.index, sc.sAt(x ?? 0), sc.zAt(y ?? 0)),
      });
    } else if (anchor !== null) {
      setCursor(clampS(sc.sAt(x ?? 0)));
    }
  };
  const onUp = () => {
    if (drag) {
      onVips?.(drag.vips);
      setDrag(null);
      return;
    }
    if (anchor !== null && cursor !== null && onSel) {
      const [a, b] = [Math.min(anchor, cursor), Math.max(anchor, cursor)];
      onSel(sc.x(b) - sc.x(a) > 5 ? { from: Math.round(a), to: Math.round(b) } : null);
    }
    setAnchor(null);
    setCursor(null);
  };
  const shown =
    anchor !== null && cursor !== null
      ? { from: Math.min(anchor, cursor), to: Math.max(anchor, cursor) }
      : sel;
  const bandY = H + 1;
  const speedY = bandY + BAND + 1;
  return (
    <svg
      ref={svg}
      width={w}
      height={speedY + BAND}
      role="img"
      aria-label="縦断図"
      data-testid="profile-chart"
      onPointerDown={onDown}
      onPointerMove={onMove}
      onPointerUp={onUp}
      style={{ touchAction: "none", cursor: onSel ? "crosshair" : undefined }}
    >
      {shown ? (
        <rect
          x={sc.x(shown.from)}
          y={0}
          width={Math.max(1, sc.x(shown.to) - sc.x(shown.from))}
          height={H}
          className="kr-range-sel"
        />
      ) : null}
      {yTicks.map((t) => (
        <g key={t}>
          <line x1={0} x2={w} y1={sc.y(t)} y2={sc.y(t)} className="kr-grid" />
          <text x={2} y={sc.y(t) - 2} className="kr-tick">
            {t} m
          </text>
        </g>
      ))}
      <path d={pathD(v.ground, sc)} className="kr-ground" />
      <path d={pathD(v.rail, sc)} className="kr-rail" />
      {vips.map((p, i) => (
        <circle
          key={i}
          cx={sc.x(p.s_m)}
          cy={sc.y(p.z_m)}
          r={onVips ? 5 : 3}
          className="kr-vip"
          style={onVips ? { cursor: "grab" } : undefined}
          data-testid={`vip-dot-${i + 1}`}
          onPointerDown={(e) => {
            if (!onVips) return;
            e.stopPropagation();
            setDrag({ index: i, vips: v.vips.map((x) => ({ ...x })) });
            svg.current?.setPointerCapture?.(e.pointerId);
          }}
        >
          <title>{`VIP ${i + 1}：${p.s_m.toFixed(0)}m、${p.z_m.toFixed(1)}m`}</title>
        </circle>
      ))}
      {v.crossings.map((c, i) => (
        <g key={`x${i}`} className={c.ok ? "kr-cross-ok" : "kr-cross-ng"}>
          <line x1={sc.x(c.s_m)} x2={sc.x(c.s_m)} y1={0} y2={H} />
          <rect x={sc.x(c.s_m) - 4} y={sc.y(c.z_other) - 2} width={8} height={4} />
          <title>{`線路 ${c.segment} と交差：離隔 ${c.dz.toFixed(1)}m（必要 ${c.required.toFixed(1)}m）${c.ok ? "" : "　不足"}`}</title>
        </g>
      ))}
      {v.grades.map((g, i) => {
        const x = (sc.x(g.from_m) + sc.x(g.to_m)) / 2;
        return sc.x(g.to_m) - sc.x(g.from_m) > 36 ? (
          <text key={i} x={x} y={H - 2} textAnchor="middle" className="kr-tick">
            {g.permil.toFixed(1)}‰
          </text>
        ) : null;
      })}
      {v.violations
        .filter((x) => x.to_m > x.from_m)
        .map((x, i) => (
          <rect
            key={i}
            x={sc.x(x.from_m)}
            y={0}
            width={Math.max(2, sc.x(x.to_m) - sc.x(x.from_m))}
            height={H}
            className={x.error ? "kr-viol-err" : "kr-viol-warn"}
          >
            <title>{x.message}</title>
          </rect>
        ))}
      {v.structures.map((s, i) => {
        const x0 = sc.x(s.from_m);
        const ww = Math.max(1, sc.x(s.to_m) - x0);
        return (
          <g key={i}>
            <rect
              x={x0}
              y={bandY}
              width={ww}
              height={BAND}
              fill={STRUCTURE_COLORS[s.kind] ?? "#999"}
            >
              <title>{`${s.label}${s.manual ? "（手動）" : ""}：${s.from_m.toFixed(0)}〜${s.to_m.toFixed(0)}m`}</title>
            </rect>
            {ww > 40 ? (
              <text x={x0 + 3} y={bandY + 11} className="kr-band-text">
                {s.label}
              </text>
            ) : null}
          </g>
        );
      })}
      {v.speed.map((s, i) => {
        const x0 = sc.x(s.from_m);
        const ww = sc.x(s.to_m) - x0;
        return (
          <g key={i}>
            <rect x={x0} y={speedY} width={Math.max(1, ww)} height={BAND} className="kr-speed">
              <title>{`${s.v_kmh}km/h（${s.reason}）`}</title>
            </rect>
            {ww > 30 ? (
              <text x={x0 + 3} y={speedY + 11} className="kr-tick">
                {s.v_kmh}
              </text>
            ) : null}
          </g>
        );
      })}
    </svg>
  );
}

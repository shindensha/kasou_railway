// 縦断図（下ドック、T-106〜T-110）。地表・計画高・VIP・構造物・制限速度を1枚に描く。
// trace: T-106, T-108, T-110
import { useLayoutEffect, useRef, useState } from "react";
import type { ProfileView } from "../ipc";
import { STRUCTURE_COLORS, makeScale, niceTicks, pathD } from "./profileChart";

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
}

const BAND = 13;

export function ProfilePanel(p: ProfilePanelProps) {
  const box = useRef<HTMLDivElement | null>(null);
  const [size, setSize] = useState({ w: 800, h: 110 });
  useLayoutEffect(() => {
    const el = box.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => setSize({ w: Math.max(200, el.clientWidth), h: Math.max(60, el.clientHeight) }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const v = p.view;
  const errors = v ? v.violations.filter((x) => x.error).length : 0;
  return (
    <div className="kr-profile" aria-label="縦断図">
      <div className="kr-profile-bar">
        <strong>縦断</strong>
        <label>
          線種{" "}
          <select aria-label="線種" value={p.lineClass} onChange={(e) => p.onClass(e.target.value as ProfilePanelProps["lineClass"])}>
            <option value="main">本線</option>
            <option value="submain">副本線</option>
            <option value="siding">側線</option>
          </select>
        </label>
        <label title="制約を超えても確定できるようにします（評価画面に記録されます）">
          <input type="checkbox" checked={p.relaxed} onChange={(e) => p.onRelaxed(e.target.checked)} /> 制約無視
        </label>
        <label title={p.canSetCost ? "建設費を評価指標として表示します（プロジェクト設定、元に戻せます）" : "プロジェクトを開くと設定できます"}>
          <input type="checkbox" checked={p.costMode} disabled={!p.canSetCost} onChange={(e) => p.onCostMode(e.target.checked)} /> 建設費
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
      </div>
      <div ref={box} className="kr-profile-chart">
        {v ? <Chart v={v} w={size.w} h={size.h} /> : <p className="kr-muted">IP を2つ以上置くと縦断図が出ます。</p>}
      </div>
    </div>
  );
}

function Chart({ v, w, h }: { v: ProfileView; w: number; h: number }) {
  // 下に構造物と制限速度の帯を2本置き、残りを縦断に使う
  const H = Math.max(30, h - 2 * BAND - 4);
  const zs = [...v.ground.map((g) => g[1]).filter((z): z is number => z !== null), ...v.rail.map((r) => r[1]), ...v.crossings.map((c) => c.z_other)];
  const sc = makeScale(v.total_len_m, zs, w, H);
  const yTicks = niceTicks(sc.zMin, sc.zMax, H > 70 ? 3 : 2);
  const bandY = H + 1;
  const speedY = bandY + BAND + 1;
  return (
    <svg width={w} height={speedY + BAND} role="img" aria-label="縦断図" data-testid="profile-chart">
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
      {v.vips.map((p, i) => (
        <circle key={i} cx={sc.x(p.s_m)} cy={sc.y(p.z_m)} r={3} className="kr-vip">
          <title>{`VIP ${i + 1}：${p.s_m.toFixed(0)}m、${p.z_m.toFixed(1)}m`}</title>
        </circle>
      ))}
      {v.crossings.map((c, i) => (
        <g key={`x${i}`} className={c.ok ? "kr-cross-ok" : "kr-cross-ng"}>
          <line x1={sc.x(c.s_m)} x2={sc.x(c.s_m)} y1={sc.y(c.z_self)} y2={sc.y(c.z_other)} />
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
            <rect x={x0} y={bandY} width={ww} height={BAND} fill={STRUCTURE_COLORS[s.kind] ?? "#999"}>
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

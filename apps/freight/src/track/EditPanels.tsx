// 線路の編集の補助パネル（右パネル、M2 の仕上げ）：属性（T-115）、手動の構造物・速度制限（T-108・T-110）、交差（T-109）。
// trace: T-108, T-109, T-110, T-115
import { useEffect, useState } from "react";
import { CLEARANCES, type AttrsInput, type ProfileView, type RangeInput } from "../ipc";
import { STRUCTURE_CHOICES } from "./ProfilePanel";

const GAUGES: [string, string][] = [
  ["1067", "1067mm（狭軌）"],
  ["1435", "1435mm（標準軌）"],
  ["1067,1435", "三線軌条（1067/1435）"],
  ["762", "762mm"],
];
const ELECTRIFICATION: [string, string][] = [
  ["dc1500", "直流 1500V"],
  ["dc750", "直流 750V"],
  ["dc600", "直流 600V"],
  ["ac20000_50", "交流 20kV 50Hz"],
  ["ac20000_60", "交流 20kV 60Hz"],
  ["ac25000_60", "交流 25kV 60Hz"],
  ["none", "非電化"],
];
const DEAD: [string, string][] = [
  ["", "なし"],
  ["dc_ac", "交直"],
  ["ac_frequency", "交流の周波数"],
  ["ac_phase", "交流の異相"],
];

export function AttrsPanel({
  attrs,
  onChange,
}: {
  attrs: AttrsInput;
  onChange: (a: AttrsInput) => void;
}) {
  const [axleText, setAxleText] = useState(
    attrs.max_axle_load_t != null ? String(attrs.max_axle_load_t) : "",
  );
  useEffect(() => {
    const want = attrs.max_axle_load_t;
    setAxleText((prev) => {
      const t = prev.trim();
      if (want == null) return t === "" ? prev : "";
      const n = Number(t);
      if (t !== "" && Number.isFinite(n) && Math.round(n * 10) / 10 === want) return prev;
      return String(want);
    });
  }, [attrs.max_axle_load_t]);
  const axleTrim = axleText.trim();
  const axleNum = Number(axleTrim);
  const axleOk = axleTrim === "" || (Number.isFinite(axleNum) && axleNum >= 5 && axleNum <= 40);
  return (
    <section className="kr-track" aria-label="線路の属性">
      <h2>線路の属性</h2>
      <div className="kr-form">
        <label>
          軌間
          <select
            aria-label="軌間"
            value={attrs.gauges}
            onChange={(e) => onChange({ ...attrs, gauges: e.target.value })}
          >
            {GAUGES.map(([k, l]) => (
              <option key={k} value={k}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          電化
          <select
            aria-label="電化方式"
            value={attrs.electrification}
            onChange={(e) =>
              onChange({
                ...attrs,
                electrification: e.target.value,
                dead_section: e.target.value === "none" ? null : attrs.dead_section,
              })
            }
          >
            {ELECTRIFICATION.map(([k, l]) => (
              <option key={k} value={k}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          デッドセクション
          <select
            aria-label="デッドセクション"
            value={attrs.dead_section ?? ""}
            disabled={attrs.electrification === "none"}
            onChange={(e) => onChange({ ...attrs, dead_section: e.target.value || null })}
          >
            {DEAD.map(([k, l]) => (
              <option key={k} value={k}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          最高速度
          <input
            aria-label="最高速度"
            className="kr-radius"
            placeholder="規格"
            value={attrs.max_speed_kmh ?? ""}
            onChange={(e) => {
              const n = Number(e.target.value);
              onChange({
                ...attrs,
                max_speed_kmh:
                  e.target.value.trim() === "" || !(n > 0) ? null : Math.min(360, Math.round(n)),
              });
            }}
          />
          km/h
        </label>
        <label>
          建築限界
          <select
            aria-label="建築限界"
            value={attrs.clearance ?? ""}
            onChange={(e) => onChange({ ...attrs, clearance: e.target.value || null })}
          >
            {CLEARANCES.map(([k, l]) => (
              <option key={k} value={k}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          許容軸重
          <input
            aria-label="許容軸重"
            className="kr-radius"
            inputMode="decimal"
            placeholder="線種の既定"
            aria-invalid={!axleOk}
            value={axleText}
            onChange={(e) => {
              const raw = e.target.value;
              setAxleText(raw);
              const trimmed = raw.trim();
              if (trimmed === "") {
                if (attrs.max_axle_load_t != null) onChange({ ...attrs, max_axle_load_t: null });
                return;
              }
              const n = Number(trimmed);
              if (Number.isFinite(n) && n >= 5 && n <= 40) {
                const rounded = Math.round(n * 10) / 10;
                if (rounded !== attrs.max_axle_load_t) {
                  onChange({ ...attrs, max_axle_load_t: rounded });
                }
              }
            }}
            onBlur={() => {
              if (axleTrim === "") return;
              if (axleOk) {
                const rounded = Math.round(axleNum * 10) / 10;
                setAxleText(String(rounded));
                if (rounded !== attrs.max_axle_load_t) {
                  onChange({ ...attrs, max_axle_load_t: rounded });
                }
              } else {
                setAxleText(attrs.max_axle_load_t != null ? String(attrs.max_axle_load_t) : "");
              }
            }}
          />
          t
        </label>
      </div>
    </section>
  );
}

const label = (k: string | null | undefined) =>
  STRUCTURE_CHOICES.find(([x]) => x === k)?.[1] ?? k ?? "";

export function ManualPanel({
  structures,
  speeds,
  onChange,
}: {
  structures: RangeInput[];
  speeds: RangeInput[];
  onChange: (structures: RangeInput[], speeds: RangeInput[]) => void;
}) {
  if (structures.length === 0 && speeds.length === 0) return null;
  return (
    <section className="kr-track" aria-label="手動の指定">
      <h2>手動の指定</h2>
      <ul className="kr-issues">
        {structures.map((r, i) => (
          <li key={`s${i}`} data-testid={`manual-structure-${i}`}>
            {label(r.kind)}：{r.from_m.toFixed(0)}〜{r.to_m.toFixed(0)}m{" "}
            <button
              type="button"
              aria-label="この構造物の指定を消す"
              onClick={() =>
                onChange(
                  structures.filter((_, k) => k !== i),
                  speeds,
                )
              }
            >
              ×
            </button>
          </li>
        ))}
        {speeds.map((r, i) => (
          <li key={`v${i}`} data-testid={`manual-speed-${i}`}>
            速度制限 {r.v_kmh}km/h：{r.from_m.toFixed(0)}〜{r.to_m.toFixed(0)}m{" "}
            <button
              type="button"
              aria-label="この速度制限を消す"
              onClick={() =>
                onChange(
                  structures,
                  speeds.filter((_, k) => k !== i),
                )
              }
            >
              ×
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

export interface CrossingListProps {
  crossings: ProfileView["crossings"];
  levelCrossings: number[];
  /** 修正案（その位置に VIP を足す） */
  onFix: (s_m: number, z: number) => void;
  onToggleLevel: (segment: number, on: boolean) => void;
}

export function CrossingList({
  crossings,
  levelCrossings,
  onFix,
  onToggleLevel,
}: CrossingListProps) {
  if (crossings.length === 0) return null;
  return (
    <section className="kr-track" aria-label="交差">
      <h2>確定した線路との交差</h2>
      <ul className="kr-issues">
        {crossings.map((c, i) => (
          <li key={i} className={c.ok ? "ok" : "ng"} data-testid={`crossing-${i}`}>
            {c.s_m.toFixed(0)}m で線路 {c.segment} と
            {c.level ? "平面交差" : c.above ? "立体交差（上）" : "立体交差（下）"}
            {c.track > 0 ? `（${c.track + 1}本目）` : ""}：
            {c.level
              ? `高さの差 ${c.dz.toFixed(1)}m`
              : `離隔 ${c.dz.toFixed(1)}m／必要 ${c.required.toFixed(1)}m`}
            <div className="row">
              {!c.ok && c.fix_z !== null ? (
                <button type="button" onClick={() => onFix(c.s_m, c.fix_z as number)}>
                  修正案を適用（{(c.fix_z as number).toFixed(1)}m）
                </button>
              ) : null}
              <label title="平面交差（ダイヤモンドクロッシング）にします。高さをそろえる必要があります">
                <input
                  type="checkbox"
                  checked={levelCrossings.includes(c.segment)}
                  onChange={(e) => onToggleLevel(c.segment, e.target.checked)}
                />{" "}
                平面交差にする
              </label>
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** 修正案：距離 s に高さ z の VIP を足す（近い VIP があれば置き換える）。端の VIP は高さだけ変える。 */
export function applyFix<T extends { s_m: number; z_m: number; rv_m: number | null }>(
  vips: readonly T[],
  s: number,
  z: number,
): T[] {
  const near = vips.findIndex((v) => Math.abs(v.s_m - s) < 20);
  if (near >= 0)
    return vips.map((v, i) => (i === near ? { ...v, z_m: Math.round(z * 10) / 10 } : v));
  const out = [
    ...vips,
    {
      s_m: Math.round(s * 10) / 10,
      z_m: Math.round(z * 10) / 10,
      rv_m: null,
    } as T,
  ];
  out.sort((a, b) => a.s_m - b.s_m);
  return out;
}

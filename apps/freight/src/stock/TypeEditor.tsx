// 車両形式の一覧と編集（T-301、VEH-001〜012）。性能曲線はグラフの点をドラッグする曲線エディタ（T-303）か、
// 「速度,値; 速度,値」の文字で入力する（どちらも同じ値を直す）。入力の検証はサービス側（E-VEH-301）でも行い、
// 誤りのある項目に印を付ける。
// trace: T-301, T-302, T-303
import { useEffect, useState } from "react";
import type { ApiError } from "@kasou/ui-core";
import type { Category, TypeDto, TypeView } from "../ipc";
import { CurveEditor } from "./CurveEditor";
import { CATEGORY_LABEL, DEAD_LABEL, POWER_LABEL, fmt1, fmtCurve, parseCurve } from "./format";

/** 新しい形式の初期値（貨車） */
export const BLANK_TYPE: TypeDto = {
  name: "",
  category: "wagon",
  max_speed_kmh: 95,
  cars: 1,
  car_length_m: 15,
  empty_mass_t: 20,
  capacity: 0,
  mass_per_pax_kg: 55,
  max_payload_t: 40,
  gamma: 0.05,
  res_a: 0.9,
  res_b: 0.012,
  res_c: 0.00012,
  tunnel_factor: 1.5,
  traction: "none",
  traction_curve: [],
  brake_curve: [[0, 2.5]],
  emergency_decel_kmhps: 3.5,
  gauges: [1067],
  power: [],
  diesel: false,
  dead_sections: [],
  tonnage: [],
  coupler: "自連",
  height_m: 3.8,
  width_m: 2.95,
  axles: 4,
};

type NumKey =
  | "max_speed_kmh"
  | "cars"
  | "car_length_m"
  | "empty_mass_t"
  | "capacity"
  | "mass_per_pax_kg"
  | "max_payload_t"
  | "gamma"
  | "res_a"
  | "res_b"
  | "res_c"
  | "tunnel_factor"
  | "emergency_decel_kmhps"
  | "height_m"
  | "width_m"
  | "axles";

const NUM_FIELDS: [NumKey, string, string][] = [
  ["max_speed_kmh", "最高速度", "km/h"],
  ["cars", "両数", "両"],
  ["car_length_m", "1両の長さ", "m"],
  ["empty_mass_t", "空車重量（全体）", "t"],
  ["capacity", "定員（全体）", "人"],
  ["mass_per_pax_kg", "1人あたりの重量", "kg"],
  ["max_payload_t", "最大積載", "t"],
  ["gamma", "回転部分の係数 γ", ""],
  ["res_a", "走行抵抗 A", "N/kN"],
  ["res_b", "走行抵抗 B", "N/kN/(km/h)"],
  ["res_c", "走行抵抗 C", "N/kN/(km/h)²"],
  ["tunnel_factor", "トンネル係数", "倍"],
  ["emergency_decel_kmhps", "非常減速度", "km/h/s"],
  ["height_m", "外形の高さ", "m"],
  ["width_m", "外形の幅", "m"],
  ["axles", "1両の軸数", "軸"],
];

/** 入力欄に印を付ける項目（サービスの entity_ids と同じ名前） */
function fieldOf(k: string): string {
  return k.startsWith("res_") ? "resistance" : k;
}

type Draft = {
  dto: TypeDto;
  nums: Record<NumKey, string>;
  traction: string;
  brake: string;
  tonnage: string;
};

function toDraft(t: TypeDto): Draft {
  const nums = {} as Record<NumKey, string>;
  for (const [k] of NUM_FIELDS) nums[k] = String(t[k]);
  return {
    dto: t,
    nums,
    traction: fmtCurve(t.traction_curve),
    brake: fmtCurve(t.brake_curve),
    tonnage: fmtCurve(t.tonnage),
  };
}

function fromDraft(d: Draft): TypeDto | string {
  const out: TypeDto = { ...d.dto };
  for (const [k, label] of NUM_FIELDS) {
    const v = Number(d.nums[k]);
    if (d.nums[k].trim() === "" || !Number.isFinite(v)) return `${label}を数で入れてください`;
    out[k] = k === "axles" || k === "cars" ? Math.round(v) : v;
  }
  const tr = parseCurve(d.traction);
  const br = parseCurve(d.brake);
  const tn = parseCurve(d.tonnage);
  if (tr === null) return "加速性能は「速度,値; 速度,値」の形で入れてください";
  if (br === null) return "減速性能は「速度,値; 速度,値」の形で入れてください";
  if (tn === null) return "牽引定数は「勾配,重量; 勾配,重量」の形で入れてください";
  out.traction_curve = out.traction === "none" ? [] : tr;
  if (out.traction === "none") {
    out.power = [];
    out.diesel = false;
    out.dead_sections = [];
  }
  out.brake_curve = br;
  out.tonnage = out.category === "loco" ? tn : [];
  return out;
}

function toggle<T>(xs: T[], x: T): T[] {
  return xs.includes(x) ? xs.filter((y) => y !== x) : [...xs, x];
}

type Props = {
  types: TypeView[];
  busy: boolean;
  /** 保存した形式の ID を返す */
  onSave: (id: number | null, data: TypeDto) => Promise<number>;
  onDelete: (id: number) => void;
  onSamples: () => void;
};

export function TypeEditor(p: Props) {
  const [selId, setSelId] = useState<number | "new" | null>(p.types[0]?.id ?? null);
  const current = typeof selId === "number" ? p.types.find((t) => t.id === selId) : undefined;
  const [draft, setDraft] = useState<Draft>(() => toDraft(current?.data ?? BLANK_TYPE));
  const [bad, setBad] = useState<string[]>([]);
  const [msg, setMsg] = useState<string | null>(null);
  const savedKey = current ? JSON.stringify(current.data) : selId === "new" ? "new" : "";
  useEffect(() => {
    if (selId === "new") return;
    if (current) setDraft(toDraft(current.data));
    setBad([]);
    setMsg(null);
  }, [savedKey]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (selId === "new") return;
    if (selId === null || !p.types.some((t) => t.id === selId)) {
      setSelId(p.types[0]?.id ?? null);
    }
  }, [p.types, selId]);
  const d = draft.dto;
  const setDto = (patch: Partial<TypeDto>) =>
    setDraft((x) => ({ ...x, dto: { ...x.dto, ...patch } }));
  const inv = (f: string) => bad.includes(f);
  const save = () => {
    const t = fromDraft(draft);
    if (typeof t === "string") {
      setMsg(t);
      return;
    }
    p.onSave(selId === "new" ? null : (selId ?? null), t).then(
      (id) => {
        setSelId(id);
        setBad([]);
        setMsg(null);
      },
      (e: ApiError) => {
        setBad(e.entity_ids ?? []);
        setMsg(e.message_ja);
      },
    );
  };

  return (
    <section className="kr-track" aria-label="形式">
      <h2>形式（{p.types.length}）</h2>
      <div className="kr-row">
        <select
          aria-label="形式を選ぶ"
          value={selId === null ? "" : String(selId)}
          onChange={(e) => setSelId(e.target.value === "new" ? "new" : Number(e.target.value))}
        >
          {p.types.map((t) => (
            <option key={t.id} value={t.id}>
              {t.data.name}（{CATEGORY_LABEL[t.data.category] ?? t.data.category}・個体 {t.units}）
            </option>
          ))}
          {selId === "new" ? <option value="new">（新しい形式）</option> : null}
        </select>
        <button
          type="button"
          onClick={() => {
            setSelId("new");
            setDraft(toDraft({ ...(current?.data ?? BLANK_TYPE), name: "" }));
            setBad([]);
            setMsg(null);
          }}
        >
          新しい形式（この形式を元に）
        </button>
        <button type="button" disabled={p.busy} onClick={p.onSamples}>
          見本を追加
        </button>
      </div>
      {selId === null ? (
        <p className="kr-muted">
          形式がありません。「見本を追加」で機関車と貨車の見本、それを使った編成を作れます。
        </p>
      ) : (
        <>
          {current ? (
            <p className="kr-small">
              長さ {fmt1(current.length_m)} m・積車／定員の重量 {fmt1(current.rated_mass_t)}{" "}
              t・積める上限 {fmt1(current.payload_limit_t)} t
            </p>
          ) : null}
          <div className="kr-form kr-type-form">
            <label>
              形式名
              <input
                aria-label="形式名"
                aria-invalid={inv("name")}
                value={d.name}
                onChange={(e) => setDto({ name: e.target.value })}
              />
            </label>
            <label>
              区分
              <select
                aria-label="区分"
                value={d.category}
                onChange={(e) => setDto({ category: e.target.value as Category })}
              >
                {Object.entries(CATEGORY_LABEL).map(([k, v]) => (
                  <option key={k} value={k}>
                    {v}
                  </option>
                ))}
              </select>
            </label>
            {NUM_FIELDS.map(([k, label, unit]) => (
              <label key={k}>
                {label}
                <input
                  aria-label={label}
                  aria-invalid={inv(fieldOf(k))}
                  inputMode="decimal"
                  value={draft.nums[k]}
                  onChange={(e) =>
                    setDraft((x) => ({ ...x, nums: { ...x.nums, [k]: e.target.value } }))
                  }
                />
                <span className="kr-small">{unit}</span>
              </label>
            ))}
            <label>
              加速性能
              <select
                aria-label="加速性能の種類"
                aria-invalid={inv("traction")}
                value={d.traction}
                onChange={(e) => setDto({ traction: e.target.value as TypeDto["traction"] })}
              >
                <option value="none">なし（客車・貨車）</option>
                <option value="accel">加速度の曲線（km/h/s、電車・気動車）</option>
                <option value="force">引張力の曲線（kN、機関車）</option>
              </select>
            </label>
            {d.traction !== "none" ? (
              <CurveEditor
                label="加速性能"
                kind={d.traction === "force" ? "force" : "accel"}
                points={parseCurve(draft.traction) ?? []}
                vmax={Number(draft.nums.max_speed_kmh) || 0}
                onChange={(pts) => setDraft((x) => ({ ...x, traction: fmtCurve(pts) }))}
              />
            ) : null}
            {d.traction !== "none" ? (
              <label>
                {d.traction === "force" ? "引張力 速度,kN" : "加速度 速度,km/h/s"}
                <textarea
                  aria-label="加速性能の曲線"
                  aria-invalid={inv("traction")}
                  rows={2}
                  value={draft.traction}
                  onChange={(e) => setDraft((x) => ({ ...x, traction: e.target.value }))}
                />
              </label>
            ) : null}
            <CurveEditor
              label="減速性能"
              kind="decel"
              points={parseCurve(draft.brake) ?? []}
              vmax={Number(draft.nums.max_speed_kmh) || 0}
              onChange={(pts) => setDraft((x) => ({ ...x, brake: fmtCurve(pts) }))}
            />
            <label>
              減速度 速度,km/h/s
              <textarea
                aria-label="減速性能の曲線"
                aria-invalid={inv("brake")}
                rows={1}
                value={draft.brake}
                onChange={(e) => setDraft((x) => ({ ...x, brake: e.target.value }))}
              />
            </label>
            {d.category === "loco" ? (
              <label>
                牽引定数 勾配‰,t
                <textarea
                  aria-label="牽引定数"
                  aria-invalid={inv("tonnage")}
                  rows={2}
                  value={draft.tonnage}
                  onChange={(e) => setDraft((x) => ({ ...x, tonnage: e.target.value }))}
                />
              </label>
            ) : null}
            <label>
              連結器
              <input
                aria-label="連結器"
                aria-invalid={inv("coupler")}
                value={d.coupler}
                onChange={(e) => setDto({ coupler: e.target.value })}
              />
            </label>
          </div>
          <fieldset className="kr-checks" aria-invalid={inv("gauges")}>
            <legend>対応軌間</legend>
            {[1067, 1435, 762].map((g) => (
              <label key={g}>
                <input
                  type="checkbox"
                  checked={d.gauges.includes(g)}
                  onChange={() => setDto({ gauges: toggle(d.gauges, g).sort((a, b) => a - b) })}
                />
                {g}mm
              </label>
            ))}
          </fieldset>
          {d.traction !== "none" ? (
            <fieldset className="kr-checks" aria-invalid={inv("power")}>
              <legend>動力</legend>
              <label>
                <input
                  type="checkbox"
                  checked={d.diesel}
                  onChange={() => setDto({ diesel: !d.diesel })}
                />
                ディーゼル（架線なしで走れる）
              </label>
              {Object.entries(POWER_LABEL).map(([k, v]) => (
                <label key={k}>
                  <input
                    type="checkbox"
                    checked={d.power.includes(k)}
                    onChange={() => setDto({ power: toggle(d.power, k) })}
                  />
                  {v}
                </label>
              ))}
              <span className="kr-small">通過できるデッドセクション：</span>
              {Object.entries(DEAD_LABEL).map(([k, v]) => (
                <label key={k}>
                  <input
                    type="checkbox"
                    checked={d.dead_sections.includes(k)}
                    onChange={() => setDto({ dead_sections: toggle(d.dead_sections, k) })}
                  />
                  {v}
                </label>
              ))}
            </fieldset>
          ) : null}
          {msg ? <p className="kr-warn">{msg}</p> : null}
          <div className="kr-row">
            <button type="button" disabled={p.busy} onClick={save}>
              {selId === "new" ? "形式を追加" : "形式を保存"}
            </button>
            {current ? (
              <button
                type="button"
                disabled={p.busy || current.units > 0}
                title={current.units > 0 ? "個体のある形式は消せません" : undefined}
                onClick={() => p.onDelete(current.id)}
              >
                形式を消す
              </button>
            ) : null}
          </div>
        </>
      )}
    </section>
  );
}

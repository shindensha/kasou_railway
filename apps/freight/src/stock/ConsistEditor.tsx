// 編成の編集（CR-01・FT-002・T-307）：車両個体の並びを左（先頭）から右へ表示し、
// 並べ替え・向き・積載・車両の出し入れは手元で変えてから「保存」で1つの操作として保存する。
// 連結・解結・反転・解散は保存済みの編成に対して行う（変更中は押せない）。
// 並べ替えはドラッグ＆ドロップか ←・→ のボタン（FT-303）。保存済みの並びについて、換算両数・
// 連結の規則（危険物の隔離・大物車の控車・重量配分、FT-305）の検査結果を出し、違反の両を赤枠にする。
// trace: T-307, FT-002, T-301, FT-303, FT-305
import { useEffect, useMemo, useState } from "react";
import type { ConsistInput, ConsistView, Slot, SlotView, TypeView, UnitView } from "../ipc";
import { CATEGORY_LABEL, fmt1 } from "./format";

type Props = {
  consist: ConsistView;
  /** どの編成にも入っていない個体 */
  freeUnits: UnitView[];
  others: ConsistView[];
  types: TypeView[];
  busy: boolean;
  onSave: (input: ConsistInput) => void;
  onSplit: (at: number) => void;
  onCouple: (other: number, atFront: boolean) => void;
  onTurn: () => void;
  onDelete: () => void;
};

type Row = SlotView;

function toSlots(rows: Row[]): Slot[] {
  return rows.map((r) => ({ unit: r.unit, reversed: r.reversed, load_t: r.load_t }));
}

export function ConsistEditor(p: Props) {
  const { consist } = p;
  const [name, setName] = useState(consist.name);
  const [rows, setRows] = useState<Row[]>(consist.slots);
  const [addUnit, setAddUnit] = useState<string>("");
  const [other, setOther] = useState<string>("");
  const otherId = p.others.some((c) => String(c.id) === other) ? other : "";
  // 保存された内容が変わったら手元の変更を捨てる
  const savedKey = JSON.stringify([consist.name, consist.slots]);
  useEffect(() => {
    setName(consist.name);
    setRows(consist.slots);
    setDrag(null);
    setOver(null);
  }, [savedKey]); // eslint-disable-line react-hooks/exhaustive-deps
  const dirty = useMemo(() => JSON.stringify([name, rows]) !== savedKey, [name, rows, savedKey]);
  const set = (i: number, patch: Partial<Row>) =>
    setRows((rs) => rs.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  const moveTo = (i: number, j: number) =>
    setRows((rs) => {
      if (i === j || j < 0 || j >= rs.length || i < 0 || i >= rs.length) return rs;
      const out = rs.slice();
      const [x] = out.splice(i, 1);
      out.splice(j, 0, x!);
      return out;
    });
  const move = (i: number, d: -1 | 1) => moveTo(i, i + d);
  const [drag, setDrag] = useState<number | null>(null);
  const [over, setOver] = useState<number | null>(null);
  const add = (front: boolean) => {
    const u = p.freeUnits.find((x) => String(x.id) === addUnit);
    if (!u) return;
    const t = p.types.find((x) => x.id === u.type_id);
    const r: Row = {
      unit: u.id,
      reversed: false,
      load_t: 0,
      code: u.code,
      type_id: u.type_id,
      type_name: u.type_name,
      category: u.category,
      length_m: t?.length_m ?? 0,
      payload_limit_t: t?.payload_limit_t ?? 0,
      symbol: null,
      hazmat: null,
      violation: false,
    };
    setRows((rs) => (front ? [r, ...rs] : [...rs, r]));
    setAddUnit("");
  };
  const loadBad = (r: Row) => !(r.load_t >= 0) || r.load_t > r.payload_limit_t + 1e-9;
  const invalid = rows.length === 0 || name.trim() === "" || rows.some(loadBad);
  const s = consist.summary;
  const length = rows.reduce((a, r) => a + r.length_m, 0);
  const rules = consist.rules ?? [];
  const errors = rules.filter((x) => x.severity === "error").length;
  const warned = new Set(rules.filter((x) => x.severity === "warning").flatMap((x) => x.positions));

  return (
    <section className="kr-track" aria-label={`編成 ${consist.name}`}>
      <div className="kr-form">
        <label>
          編成名
          <input value={name} onChange={(e) => setName(e.target.value)} aria-label="編成名" />
        </label>
      </div>
      <p className="kr-small">
        左が先頭（進行方向）。{rows.length} 個体・{fmt1(length)} m
        {dirty ? "（変更あり、未保存）" : ""}
      </p>
      <ol className="kr-strip" aria-label="車両の並び">
        {rows.map((r, i) => (
          <li
            key={`${r.unit}`}
            className={
              `kr-car is-${r.category}${r.reversed ? " is-reversed" : ""}` +
              (!dirty && r.violation ? " is-violation" : "") +
              (!dirty && !r.violation && warned.has(i) ? " is-warning" : "") +
              (over === i && drag !== null && drag !== i ? " is-drop" : "")
            }
            data-testid={`car-${i}`}
            draggable
            aria-invalid={!dirty && r.violation ? true : undefined}
            onDragStart={(e) => {
              setDrag(i);
              e.dataTransfer?.setData("text/plain", String(i));
            }}
            onDragOver={(e) => {
              if (drag === null) return;
              e.preventDefault();
              setOver(i);
            }}
            onDragLeave={(e) => {
              if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
                setOver((o) => (o === i ? null : o));
              }
            }}
            onDrop={(e) => {
              e.preventDefault();
              if (drag !== null) moveTo(drag, i);
              setDrag(null);
              setOver(null);
            }}
            onDragEnd={() => {
              setDrag(null);
              setOver(null);
            }}
          >
            <div className="kr-car-head">
              <span className="kr-car-no">{i + 1}</span>
              <strong>{r.code}</strong>
              {r.symbol ? <span className="kr-badge">{r.symbol}</span> : null}
              {r.hazmat ? (
                <span className="kr-badge is-hazmat" title={`危険物 区分 ${r.hazmat}`}>
                  危{r.hazmat}
                </span>
              ) : null}
            </div>
            <div className="kr-small">{r.type_name}</div>
            <div className="kr-small">
              {CATEGORY_LABEL[r.category] ?? r.category}
              {r.reversed ? "・逆向き" : ""}
            </div>
            {r.payload_limit_t > 0 ? (
              <label className="kr-small">
                積載
                <input
                  className="kr-num"
                  type="number"
                  min={0}
                  step={0.1}
                  value={r.load_t}
                  aria-label={`${r.code} の積載`}
                  aria-invalid={loadBad(r)}
                  onChange={(e) => set(i, { load_t: Number(e.target.value) })}
                />
                t
              </label>
            ) : null}
            <div className="kr-car-tools">
              <button
                type="button"
                aria-label={`${r.code} を前へ`}
                disabled={i === 0}
                onClick={() => move(i, -1)}
              >
                ←
              </button>
              <button
                type="button"
                aria-label={`${r.code} を後ろへ`}
                disabled={i === rows.length - 1}
                onClick={() => move(i, 1)}
              >
                →
              </button>
              <button
                type="button"
                aria-label={`${r.code} の向きを変える`}
                onClick={() => set(i, { reversed: !r.reversed })}
              >
                ⇄
              </button>
              <button
                type="button"
                aria-label={`${r.code} を外す`}
                onClick={() => setRows((rs) => rs.filter((_, j) => j !== i))}
              >
                ×
              </button>
            </div>
            {i < rows.length - 1 ? (
              <button
                type="button"
                className="kr-car-split"
                disabled={dirty || p.busy}
                title={dirty ? "先に保存してください" : undefined}
                aria-label={`${i + 1} 両目の後ろで切り離す`}
                onClick={() => p.onSplit(i + 1)}
              >
                ここで切り離す
              </button>
            ) : null}
          </li>
        ))}
      </ol>
      <div className="kr-row">
        <select aria-label="足す個体" value={addUnit} onChange={(e) => setAddUnit(e.target.value)}>
          <option value="">（編成に入っていない個体）</option>
          {p.freeUnits
            .filter((u) => !rows.some((r) => r.unit === u.id))
            .map((u) => (
              <option key={u.id} value={u.id}>
                {u.code}（{u.type_name}）
              </option>
            ))}
        </select>
        <button type="button" disabled={!addUnit} onClick={() => add(true)}>
          前に足す
        </button>
        <button type="button" disabled={!addUnit} onClick={() => add(false)}>
          後ろに足す
        </button>
      </div>
      <div className="kr-row">
        <button
          type="button"
          disabled={!dirty || invalid || p.busy}
          onClick={() => p.onSave({ id: consist.id, name: name.trim(), slots: toSlots(rows) })}
        >
          保存
        </button>
        <button
          type="button"
          disabled={!dirty}
          onClick={() => {
            setName(consist.name);
            setRows(consist.slots);
          }}
        >
          変更を捨てる
        </button>
        <button type="button" disabled={dirty || p.busy} onClick={p.onTurn}>
          向きを反転
        </button>
        <button type="button" disabled={p.busy} onClick={p.onDelete}>
          解散
        </button>
      </div>
      {p.others.length > 0 ? (
        <div className="kr-row">
          <select
            aria-label="連結する編成"
            value={otherId}
            onChange={(e) => setOther(e.target.value)}
          >
            <option value="">（連結する編成）</option>
            {p.others.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
          <button
            type="button"
            disabled={!otherId || dirty || p.busy}
            onClick={() => p.onCouple(Number(otherId), true)}
          >
            前に連結
          </button>
          <button
            type="button"
            disabled={!otherId || dirty || p.busy}
            onClick={() => p.onCouple(Number(otherId), false)}
          >
            後ろに連結
          </button>
        </div>
      ) : null}
      {consist.issues.length > 0 ? (
        <ul className="kr-issues">
          {consist.issues.map((x, i) => (
            <li key={i} className="ng">
              {x}
            </li>
          ))}
        </ul>
      ) : null}
      <div aria-label="連結の検査" className="kr-rules">
        {dirty ? (
          <p className="kr-muted">保存すると連結の規則を検査し直します。</p>
        ) : rules.length === 0 ? (
          <p className="kr-small">連結の規則：問題ありません</p>
        ) : (
          <ul className="kr-issues">
            {rules.map((x, i) => (
              <li key={i} className={x.severity === "error" ? "ng" : "warn"}>
                {x.severity === "error" ? "規則違反：" : "注意："}
                {x.message}
              </li>
            ))}
          </ul>
        )}
        {!dirty && errors > 0 ? (
          <p className="kr-small">規則違反のある編成は列車に使えません（E-TT-507）。</p>
        ) : null}
      </div>
      {s ? (
        <dl className="kv" aria-label="編成の性能">
          <dt>長さ・両数</dt>
          <dd>
            {fmt1(s.length_m)} m・{s.cars} 両
          </dd>
          <dt>重量</dt>
          <dd>
            {fmt1(s.mass_t)} t（被牽引 {fmt1(s.hauled_t)} t）
          </dd>
          <dt>最高速度</dt>
          <dd>{fmt1(s.max_speed_kmh)} km/h</dd>
          <dt>起動加速度</dt>
          <dd>
            {s.start_accel_kmhps.toFixed(2)} km/h/s（引張力 {fmt1(s.start_force_kn)} kN）
          </dd>
          {consist.conversion !== undefined ? (
            <>
              <dt>換算両数</dt>
              <dd>{fmt1(consist.conversion)} 両</dd>
            </>
          ) : null}
          {consist.height_m != null ? (
            <>
              <dt>外形の高さ</dt>
              <dd title="積んだコンテナを含む。通れる線路の建築限界">
                {consist.height_m.toFixed(2)} m（{consist.clearance ?? ""}）
              </dd>
            </>
          ) : null}
          <dt>減速度</dt>
          <dd>{s.brake_decel_kmhps.toFixed(2)} km/h/s</dd>
          <dt>軌間</dt>
          <dd>{s.gauges.length ? s.gauges.map((g) => `${g}mm`).join("・") : "共通の軌間なし"}</dd>
        </dl>
      ) : consist.issues.length === 0 ? (
        <p className="kr-muted">動力車がないので走れません（貨車だけの編成）。</p>
      ) : null}
    </section>
  );
}

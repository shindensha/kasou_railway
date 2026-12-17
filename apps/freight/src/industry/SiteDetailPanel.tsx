// 拠点の詳細パネル（FT-211）：規模、入荷・出荷（1日の量・ロット数・適合する貨車）、日ごとの見通し。
// 見通しは「原料が足りて製品を毎日運び出す」としたときの計算（取引・輸送は M5 以降）。
// trace: FT-211
import type { Flow, SiteDetail } from "../ipc";
import { fmtArea, fmtT } from "./geom";

const WD = ["月", "火", "水", "木", "金", "土", "日"];

function FlowTable({ title, flows, label }: { title: string; flows: Flow[]; label: string }) {
  if (flows.length === 0) return null;
  return (
    <table className="kr-table" aria-label={label}>
      <thead>
        <tr>
          <th>{title}</th>
          <th>1日の量</th>
          <th>ロット/日</th>
          <th>運べる貨車・コンテナ</th>
        </tr>
      </thead>
      <tbody>
        {flows.map((f) => (
          <tr key={f.product}>
            <td>{f.name}</td>
            <td>{fmtT(f.t_day)} t</td>
            <td>{f.lots_day.toFixed(1)}</td>
            <td className="kr-small">{f.carriers.join("・")}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function SiteDetailPanel({ detail }: { detail: SiteDetail }) {
  const c = detail.capacity;
  const city = detail.kind === "city";
  return (
    <div className="kr-site-detail" data-testid="site-detail">
      <h2>
        {detail.name}
        <span className="kr-small">
          （{detail.recipe_name}・{detail.kind_label}）
        </span>
      </h2>
      <dl className="kv">
        <dt>面積</dt>
        <dd>{fmtArea(detail.area_m2)}</dd>
        {c?.capacity_t_day !== null && c?.capacity_t_day !== undefined ? (
          <>
            <dt>能力</dt>
            <dd data-testid="detail-capacity">
              {fmtT(c.capacity_t_day)} t/日（面積 × 係数 × 倍率 {detail.capacity_factor}）
            </dd>
          </>
        ) : null}
        {c?.storage_t !== null && c?.storage_t !== undefined ? (
          <>
            <dt>保管能力</dt>
            <dd>
              {fmtT(c.storage_t)} t（{detail.storage_floors} 階）
            </dd>
            <dt>扱う品目</dt>
            <dd>{detail.stores.join("・")}</dd>
          </>
        ) : null}
        {city ? (
          <>
            <dt>人口</dt>
            <dd>{(detail.population ?? 0).toLocaleString("ja-JP")} 人</dd>
          </>
        ) : null}
        {c?.input_limit_t ? (
          <>
            <dt>{city ? "目標の在庫" : "原料在庫の上限"}</dt>
            <dd>{fmtT(c.input_limit_t)} t</dd>
          </>
        ) : null}
        {c?.output_limit_t ? (
          <>
            <dt>{city ? "発生品目の在庫上限" : "製品在庫の上限"}</dt>
            <dd>{fmtT(c.output_limit_t)} t</dd>
          </>
        ) : null}
      </dl>
      {c ? (
        <div className="kr-row kr-wrap">
          <FlowTable title={city ? "消費" : "入荷（原料）"} flows={c.inputs} label="入荷" />
          <FlowTable title={city ? "発生" : "出荷（製品）"} flows={c.outputs} label="出荷" />
        </div>
      ) : null}
      {detail.outlook.length > 0 ? (
        <>
          <h3>日ごとの見通し（原料が足りて、毎日運び出すとき）</h3>
          <table className="kr-table" aria-label="日ごとの見通し" data-testid="site-outlook">
            <thead>
              <tr>
                <th>日付</th>
                <th>係数</th>
                <th>{city || detail.kind === "consumer" ? "消費" : "投入"}</th>
                <th>{city ? "発生" : detail.kind === "consumer" ? "" : "出荷できる"}</th>
                <th>状態</th>
              </tr>
            </thead>
            <tbody>
              {detail.outlook.map((d) => (
                <tr key={d.day}>
                  <td>
                    {d.date.m}/{d.date.d}（{WD[d.weekday]}）{d.holiday ? ` ${d.holiday}` : ""}
                  </td>
                  <td>{d.factor.toFixed(2)}</td>
                  <td>{fmtT(d.produced_t)} t</td>
                  <td>{detail.kind === "consumer" ? "" : `${fmtT(d.ready_t)} t`}</td>
                  <td>{d.status}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      ) : detail.kind === "warehouse" ? (
        <p className="kr-muted">
          倉庫は届いた品目を保管し、注文に応じて出荷します（取引は M5 以降）。
        </p>
      ) : !detail.active ? (
        <p className="kr-muted">操業を止めています。</p>
      ) : null}
    </div>
  );
}

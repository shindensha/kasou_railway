// 港の調整（右の欄）と港の詳細（下ドック）（FT-212・FT-213、F18 §8・§10）。
// 港の位置・港名・種別は変えられない（AC-F18-2）。変えられるのは有効・無効、能力の倍率、ふ頭と取扱品目。
// trace: FT-212, FT-213
import { useState } from "react";
import type {
  PortDetail,
  PortTerminal,
  PortUpdate,
  PortView,
  TerminalDetail,
  TradeSpec,
} from "../ipc";
import { fmtT } from "./geom";

const WD = ["月", "火", "水", "木", "金", "土", "日"];
const TK_LABEL: Record<string, string> = {
  container: "コンテナふ頭",
  bulk: "ばら積みふ頭",
  liquid: "液体ふ頭",
  general: "一般貨物ふ頭",
};

function d2s(d: { m: number; d: number } | null): string {
  return d ? `${d.m}/${d.d}` : "―";
}

function parseFinite(v: string): number | null {
  const trimmed = v.replace(/,/g, "").trim();
  if (trimmed === "") return null;
  const n = Number(trimmed);
  return Number.isFinite(n) ? n : null;
}

function draftKey(kind: string, x: TradeSpec, field: "monthly" | "lot"): string {
  return `${kind}:${x.direction}:${x.product}:${field}`;
}

/** 港の調整（有効・倍率・ふ頭・取扱品目）。 */
export function PortInspector({
  port,
  detail,
  products,
  busy,
  onSave,
}: {
  port: PortView;
  detail: PortDetail | null;
  products: { id: string; name: string }[];
  busy: boolean;
  onSave: (u: PortUpdate) => void;
}) {
  const [enabled, setEnabled] = useState(port.enabled);
  const [factor, setFactor] = useState(String(port.capacity_factor));
  // 調整中のふ頭（null は既定値のまま）
  const [terms, setTerms] = useState<PortTerminal[] | null>(port.terminals);
  // 数値欄の編集中テキスト（空欄・小数点・不正文字列で入力欄が壊れないように保持）
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const base: PortTerminal[] = terms ?? detail?.terminal_details.map(stripDetail) ?? [];
  const edit = (f: (ts: PortTerminal[]) => PortTerminal[]) =>
    setTerms(f(base.map((t) => ({ ...t, trades: t.trades.map((x) => ({ ...x })) }))));
  const setTrade = (ti: number, xi: number, patch: Partial<TradeSpec>) =>
    edit((ts) => {
      ts[ti]!.trades[xi] = { ...ts[ti]!.trades[xi]!, ...patch };
      return ts;
    });
  const pool: PortTerminal[] = [
    ...(detail?.terminal_details.map(stripDetail) ?? []),
    ...(detail?.available_terminals ?? []),
  ];
  const avail = pool.filter((a) => !base.some((t) => t.kind === a.kind));
  const name = (id: string) => products.find((p) => p.id === id)?.name ?? id;
  return (
    <section className="kr-track" aria-label="選んだ港">
      <h2>
        {port.name}
        <span className="kr-small">
          （{port.kind_label}・港湾コード {port.code}）
        </span>
      </h2>
      <p className="kr-small">港の位置・港名・種別は実在の港のまま変えられません。</p>
      <div className="kr-form">
        <label>
          <input
            type="checkbox"
            aria-label="港を使う"
            checked={enabled}
            onChange={() => setEnabled(!enabled)}
          />
          この港を使う（輸出入する）
        </label>
        <label>
          能力の倍率
          <input
            aria-label="港の能力の倍率"
            className="kr-radius"
            value={factor}
            onChange={(e) => setFactor(e.target.value)}
          />
        </label>
      </div>
      {base.map((t, ti) => (
        <div key={t.kind} className="kr-port-terminal" data-testid={`port-terminal-${t.kind}`}>
          <h3>
            {TK_LABEL[t.kind]}
            <button
              type="button"
              className="kr-small"
              onClick={() => {
                setDrafts((d) =>
                  Object.fromEntries(
                    Object.entries(d).filter(([k]) => !k.startsWith(`${t.kind}:`)),
                  ),
                );
                edit((ts) => ts.filter((_, j) => j !== ti));
              }}
            >
              このふ頭をなくす
            </button>
          </h3>
          {t.kind === "container" ? (
            <label>
              定期便の入港
              <select
                aria-label="定期便の曜日"
                value={t.liner_weekday ?? 2}
                onChange={(e) =>
                  edit((ts) => {
                    ts[ti] = { ...ts[ti]!, liner_weekday: Number(e.target.value) };
                    return ts;
                  })
                }
              >
                {WD.map((w, i) => (
                  <option key={w} value={i}>
                    毎週{w}曜（翌日出港）
                  </option>
                ))}
              </select>
            </label>
          ) : null}
          <table className="kr-table" aria-label={`${TK_LABEL[t.kind]}の取扱品目`}>
            <thead>
              <tr>
                <th>品目</th>
                <th>向き</th>
                <th>月間 [t]</th>
                <th>1隻 [t]</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {t.trades.map((x, xi) => (
                <tr key={`${x.direction}-${x.product}`}>
                  <td>{name(x.product)}</td>
                  <td>{x.direction === "import" ? "輸入" : "輸出"}</td>
                  <td>
                    <input
                      aria-label={`${name(x.product)}の月間の量`}
                      className="kr-num-wide"
                      value={drafts[draftKey(t.kind, x, "monthly")] ?? String(x.monthly_t)}
                      onChange={(e) => {
                        const v = e.target.value;
                        const k = draftKey(t.kind, x, "monthly");
                        setDrafts((d) => ({ ...d, [k]: v }));
                        setTrade(ti, xi, { monthly_t: parseFinite(v) ?? -1 });
                      }}
                    />
                  </td>
                  <td>
                    <input
                      aria-label={`${name(x.product)}の1隻の量`}
                      className="kr-num-wide"
                      value={drafts[draftKey(t.kind, x, "lot")] ?? String(x.ship_lot_t)}
                      onChange={(e) => {
                        const v = e.target.value;
                        const k = draftKey(t.kind, x, "lot");
                        setDrafts((d) => ({ ...d, [k]: v }));
                        setTrade(ti, xi, { ship_lot_t: parseFinite(v) ?? -1 });
                      }}
                    />
                  </td>
                  <td>
                    <button
                      type="button"
                      aria-label={`${name(x.product)}をやめる`}
                      onClick={() => {
                        setDrafts((d) => {
                          const next = { ...d };
                          delete next[draftKey(t.kind, x, "monthly")];
                          delete next[draftKey(t.kind, x, "lot")];
                          return next;
                        });
                        edit((ts) => {
                          ts[ti]!.trades.splice(xi, 1);
                          return ts;
                        });
                      }}
                    >
                      ×
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ))}
      {avail.length > 0 ? (
        <div className="kr-row">
          {avail.map((a) => (
            <button
              key={a.kind}
              type="button"
              onClick={() =>
                edit((ts) => [...ts, { ...a, trades: a.trades.map((x) => ({ ...x })) }])
              }
            >
              {TK_LABEL[a.kind]}を足す
            </button>
          ))}
        </div>
      ) : null}
      <div className="kr-row">
        <button
          type="button"
          disabled={busy}
          onClick={() =>
            onSave({
              id: port.id,
              enabled,
              capacity_factor: parseFinite(factor) ?? 0,
              terminals: terms,
            })
          }
        >
          港の調整を保存
        </button>
        {port.custom_terminals || terms !== null ? (
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              setTerms(null);
              setDrafts({});
              onSave({
                id: port.id,
                enabled,
                capacity_factor: parseFinite(factor) ?? 0,
                terminals: null,
              });
            }}
          >
            ふ頭を既定に戻す
          </button>
        ) : null}
      </div>
    </section>
  );
}

/** 詳細から調整用のふ頭の値だけを取り出す */
export function stripDetail(t: TerminalDetail): PortTerminal {
  return {
    kind: t.kind,
    storage: t.storage,
    handling_per_day: t.handling_per_day,
    gate_per_day: t.gate_per_day,
    free_time_days: t.free_time_days,
    trades: t.trades.map((x) => ({
      direction: x.direction,
      product: x.product,
      monthly_t: x.monthly_t,
      ship_lot_t: x.ship_lot_t,
      lead_time_days: x.lead_time_days,
    })),
    ...(t.liner_weekday !== undefined ? { liner_weekday: t.liner_weekday } : {}),
    ...(t.cutoff_minute !== undefined ? { cutoff_minute: t.cutoff_minute } : {}),
    ...(t.box_t !== undefined ? { box_t: t.box_t } : {}),
  };
}

/** 港の詳細（ふ頭ごとの能力・定期便・品目ごとの見通し）。 */
export function PortDetailPanel({
  detail,
  attribution,
}: {
  detail: PortDetail;
  attribution: string | null;
}) {
  return (
    <div className="kr-site-detail" data-testid="port-detail">
      <h2>
        {detail.name}
        <span className="kr-small">
          （{detail.kind_label}・規模 {detail.scale.toFixed(2)} × 倍率 {detail.capacity_factor}
          {detail.enabled ? "" : "・使わない"}）
        </span>
      </h2>
      {detail.terminal_details.map((t) => (
        <div key={t.kind} className="kr-port-terminal">
          <h3>{t.label}</h3>
          <p className="kr-small">
            保管 {fmtT(t.storage)} {t.unit}・船からの荷役 {fmtT(t.handling_per_day)} {t.unit}
            /日・陸側 {fmtT(t.gate_per_day)} {t.unit}/日 ・保管の目安 {t.free_time_days} 日
          </p>
          {t.cutoff ? (
            <p data-testid="port-liner">
              定期便：次の入港 {d2s(t.next_call)}・出港 {d2s(t.next_departure)}、輸出の締切{" "}
              {t.cutoff}（遅れたコンテナは次の便）、1便の輸入 {t.import_boxes_per_call} 個
            </p>
          ) : null}
          <table className="kr-table" aria-label={`${t.label}の見通し`}>
            <thead>
              <tr>
                <th>品目</th>
                <th>向き</th>
                <th>月間</th>
                <th>1隻</th>
                {t.kind === "container" ? null : (
                  <>
                    <th>{detail.outlook_days}日の隻数</th>
                    <th>在庫切れ</th>
                    <th>平均の在庫</th>
                    <th>最初の船</th>
                  </>
                )}
              </tr>
            </thead>
            <tbody>
              {t.trades.map((x) => (
                <tr key={`${x.direction}-${x.product}`}>
                  <td>{x.name}</td>
                  <td>{x.direction === "import" ? "輸入" : "輸出"}</td>
                  <td>{fmtT(x.monthly_t)} t</td>
                  <td>{fmtT(x.ship_lot_t)} t</td>
                  {t.kind === "container" ? null : (
                    <>
                      <td>{x.ships}</td>
                      <td>{x.direction === "import" ? `${x.stockout_days} 日` : ""}</td>
                      <td>{fmtT(x.avg_stock_t)} t</td>
                      <td>{d2s(x.first_eta)}</td>
                    </>
                  )}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ))}
      <p className="kr-small">
        見通しは、内陸の引き取り・持ち込みが毎日「月間の量 ÷ 30」あるときの {detail.outlook_days}
        日の計算（輸入は発注点を自動で引き上げる）。
      </p>
      {attribution ? (
        <p className="kr-small" data-testid="port-attribution">
          出典：{attribution}
        </p>
      ) : null}
    </div>
  );
}

// 貨車（FT-301）：貨車形式の区分・積める品目・換算両数の設定と、貨車個体の状態・置き場所・積荷の追跡。
// 形式そのもの（長さ・自重・最大積載）と個体は「形式」「個体」のタブで作る。
// trace: FT-301, FT-307
import { useState } from "react";
import type {
  WagonAction,
  WagonCategory,
  WagonSpec,
  WagonsView,
  WagonTypeView,
  WagonView,
} from "../ipc";

type Props = {
  view: WagonsView;
  busy: boolean;
  onSaveSpec: (typeId: number, spec: WagonSpec | null) => void;
  onAct: (ids: number[], action: WagonAction) => void;
};

const STATUS_FILTERS: [string, string][] = [
  ["", "すべて"],
  ["empty", "空車"],
  ["loading", "積込中"],
  ["loaded", "積車"],
  ["unloading", "取卸中"],
  ["maintenance", "検修"],
  ["reserved", "予約"],
];

const parseOptNum = (s: string): number | null => {
  const t = s.replace(/,/g, "").trim();
  if (t === "") return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : -1;
};

const parseReqNum = (s: string): number => {
  const t = s.replace(/,/g, "").trim();
  if (t === "") return 0;
  const n = Number(t);
  return Number.isFinite(n) ? n : -1;
};

function SpecEditor({
  t,
  view,
  busy,
  onSave,
}: {
  t: WagonTypeView;
  view: WagonsView;
  busy: boolean;
  onSave: Props["onSaveSpec"];
}) {
  const base = t.spec ?? t.suggested;
  const [category, setCategory] = useState<WagonCategory>(base?.category ?? "covered");
  const [hazmat, setHazmat] = useState(base?.hazmat_ok ?? false);
  const [kickable, setKickable] = useState(base?.kickable ?? true);
  const [convE, setConvE] = useState(String(base?.conv_empty ?? 1.2));
  const [convL, setConvL] = useState(String(base?.conv_loaded ?? 3.2));
  const [volume, setVolume] = useState(base?.volume_m3 == null ? "" : String(base.volume_m3));
  const [deck, setDeck] = useState(base?.deck_m == null ? "" : String(base.deck_m));
  const [deckH, setDeckH] = useState(base?.deck_height_m == null ? "" : String(base.deck_height_m));
  const [ft40, setFt40] = useState(base?.ft40_ok ?? false);
  const [products, setProducts] = useState<string[]>(base?.products ?? []);
  const isContainer = category === "container";
  const spec: WagonSpec = {
    category,
    products: isContainer ? [] : products,
    volume_m3: parseOptNum(volume),
    deck_m: isContainer ? parseOptNum(deck) : null,
    container_kinds: isContainer ? (t.spec?.container_kinds ?? []) : [],
    deck_height_m: isContainer ? parseOptNum(deckH) : null,
    ft40_ok: isContainer && ft40,
    hazmat_ok: hazmat,
    kickable,
    conv_empty: parseReqNum(convE),
    conv_loaded: parseReqNum(convL),
  };
  const toggle = (id: string) =>
    setProducts((p) => (p.includes(id) ? p.filter((x) => x !== id) : [...p, id]));
  return (
    <div className="kr-form" aria-label={`${t.name} の貨車の設定`}>
      <label>
        区分
        <select
          aria-label="区分"
          value={category}
          onChange={(e) => {
            const next = e.target.value as WagonCategory;
            setCategory(next);
            if (next === "container" && deck.trim() === "") setDeck("20");
          }}
        >
          {view.categories.map((c) => (
            <option key={c.code} value={c.code}>
              {c.symbol}（{c.label}）
            </option>
          ))}
        </select>
      </label>
      <label>
        換算両数（空車）
        <input
          aria-label="換算両数（空車）"
          value={convE}
          onChange={(e) => setConvE(e.target.value)}
        />
      </label>
      <label>
        換算両数（積車）
        <input
          aria-label="換算両数（積車）"
          value={convL}
          onChange={(e) => setConvL(e.target.value)}
        />
      </label>
      <label>
        容積 m³（空欄は制限なし）
        <input aria-label="容積" value={volume} onChange={(e) => setVolume(e.target.value)} />
      </label>
      {isContainer ? (
        <label>
          デッキ長 m
          <input aria-label="デッキ長" value={deck} onChange={(e) => setDeck(e.target.value)} />
        </label>
      ) : null}
      {isContainer ? (
        <>
          <label>
            デッキの高さ m（空欄は標準の 1.0。0.8 以下が低床）
            <input
              aria-label="デッキの高さ"
              value={deckH}
              onChange={(e) => setDeckH(e.target.value)}
            />
          </label>
          <label>
            <input type="checkbox" checked={ft40} onChange={(e) => setFt40(e.target.checked)} />
            40ft コンテナに対応
          </label>
        </>
      ) : null}
      <label>
        <input type="checkbox" checked={hazmat} onChange={(e) => setHazmat(e.target.checked)} />
        危険物を積める
      </label>
      <label>
        <input type="checkbox" checked={kickable} onChange={(e) => setKickable(e.target.checked)} />
        突放できる
      </label>
      {isContainer ? (
        <p className="kr-small">コンテナ車の品目は、載せるコンテナで決まります。</p>
      ) : (
        <fieldset>
          <legend>専用にする品目（選ばなければ区分に合うすべて）</legend>
          {view.products.map(([id, name]) => (
            <label key={id}>
              <input
                type="checkbox"
                aria-label={`専用品目 ${name}`}
                checked={products.includes(id)}
                onChange={() => toggle(id)}
              />
              {name}
            </label>
          ))}
        </fieldset>
      )}
      <div className="kr-row">
        <button type="button" disabled={busy} onClick={() => onSave(t.id, spec)}>
          貨車の設定を保存
        </button>
        {t.spec ? (
          <button type="button" disabled={busy} onClick={() => onSave(t.id, null)}>
            設定を外す
          </button>
        ) : null}
      </div>
    </div>
  );
}

function statusKind(w: WagonView) {
  return w.status.kind;
}

export function WagonsPanel(p: Props) {
  const [typeSel, setTypeSel] = useState<number | null>(null);
  const [filter, setFilter] = useState("");
  const [typeFilter, setTypeFilter] = useState("");
  const [sel, setSel] = useState<number[]>([]);
  const [product, setProduct] = useState("");
  const [tonnes, setTonnes] = useState("");
  const t = p.view.types.find((x) => x.id === typeSel) ?? null;
  const shown = p.view.wagons.filter(
    (w) =>
      (filter === "" || statusKind(w) === filter) &&
      (typeFilter === "" || w.type_id === Number(typeFilter)),
  );
  const selected = shown.filter((w) => sel.includes(w.id));
  const act = (a: WagonAction) => {
    if (selected.length > 0)
      p.onAct(
        selected.map((w) => w.id),
        a,
      );
  };
  const tn = Number(tonnes);
  const loadOk = product !== "" && tonnes.trim() !== "" && Number.isFinite(tn) && tn > 0;
  const toggle = (id: number) =>
    setSel((s) => (s.includes(id) ? s.filter((x) => x !== id) : [...s, id]));

  return (
    <section className="kr-track" aria-label="貨車">
      <h2>貨車形式（{p.view.types.length}）</h2>
      {p.view.types.length === 0 ? (
        <p className="kr-muted">
          貨車の形式がありません。「形式」で区分を「貨車」にした形式を作るか、見本を追加してください。
        </p>
      ) : (
        <table className="kr-table" aria-label="貨車形式の一覧">
          <thead>
            <tr>
              <th>形式</th>
              <th>区分</th>
              <th>最大積載</th>
              <th>換算両数</th>
              <th>運べる品目</th>
              <th>個体</th>
            </tr>
          </thead>
          <tbody>
            {p.view.types.map((x) => (
              <tr
                key={x.id}
                className={x.id === typeSel ? "is-selected" : ""}
                onClick={() => setTypeSel(x.id)}
              >
                <td>
                  <button type="button" className="kr-link" onClick={() => setTypeSel(x.id)}>
                    {x.name}
                  </button>
                </td>
                <td>{x.symbol ?? "未設定"}</td>
                <td>{x.max_payload_t} t</td>
                <td>{x.spec ? `${x.spec.conv_empty} / ${x.spec.conv_loaded}` : "—"}</td>
                <td className="kr-small">
                  {x.spec
                    ? x.spec.category === "container"
                      ? "コンテナで決まる"
                      : x.carries.map(([, n]) => n).join("・")
                    : "—"}
                </td>
                <td>{x.units}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {t ? (
        <SpecEditor
          key={`${t.id}:${JSON.stringify(t.spec)}`}
          t={t}
          view={p.view}
          busy={p.busy}
          onSave={p.onSaveSpec}
        />
      ) : null}

      <h2>貨車個体（{p.view.wagons.length}）</h2>
      <div className="kr-row">
        <select aria-label="状態で絞る" value={filter} onChange={(e) => setFilter(e.target.value)}>
          {STATUS_FILTERS.map(([v, l]) => (
            <option key={v} value={v}>
              {l}
            </option>
          ))}
        </select>
        <select
          aria-label="形式で絞る"
          value={typeFilter}
          onChange={(e) => setTypeFilter(e.target.value)}
        >
          <option value="">すべての形式</option>
          {p.view.types.map((x) => (
            <option key={x.id} value={x.id}>
              {x.name}
            </option>
          ))}
        </select>
      </div>
      {shown.length === 0 ? (
        <p className="kr-muted">該当する貨車がありません。</p>
      ) : (
        <table className="kr-table" aria-label="貨車個体の一覧">
          <thead>
            <tr>
              <th />
              <th>番号</th>
              <th>区分</th>
              <th>状態</th>
              <th>場所</th>
              <th>積荷</th>
              <th>換算</th>
              <th>走行 km</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((w) => (
              <tr key={w.id}>
                <td>
                  <input
                    type="checkbox"
                    aria-label={`${w.code} を選ぶ`}
                    checked={sel.includes(w.id)}
                    onChange={() => toggle(w.id)}
                  />
                </td>
                <td>{w.code}</td>
                <td>{w.symbol ?? "未設定"}</td>
                <td>{w.status_label}</td>
                <td>{w.location_label}</td>
                <td>{w.load ? `${w.product_name ?? w.load.product} ${w.load.tonnes} t` : "—"}</td>
                <td>{w.conversion ?? "—"}</td>
                <td>{w.odometer_km.toFixed(0)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <p className="kr-small">選んだ貨車：{selected.length}</p>
      <div className="kr-row">
        <select aria-label="積む品目" value={product} onChange={(e) => setProduct(e.target.value)}>
          <option value="">（品目を選ぶ）</option>
          {p.view.products.map(([id, name]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
        <input
          aria-label="積む量 t"
          placeholder="t"
          value={tonnes}
          onChange={(e) => setTonnes(e.target.value)}
        />
        <button
          type="button"
          disabled={!loadOk || selected.length === 0 || p.busy}
          onClick={() => act({ kind: "start_loading", product, tonnes: tn })}
        >
          積込
        </button>
        <button
          type="button"
          disabled={selected.length === 0 || p.busy}
          onClick={() => act({ kind: "finish_loading" })}
        >
          積込完了
        </button>
        <button
          type="button"
          disabled={selected.length === 0 || p.busy}
          onClick={() => act({ kind: "start_unloading" })}
        >
          取卸
        </button>
        <button
          type="button"
          disabled={selected.length === 0 || p.busy}
          onClick={() => act({ kind: "finish_unloading" })}
        >
          取卸完了
        </button>
      </div>
      <div className="kr-row">
        <button
          type="button"
          disabled={selected.length === 0 || p.busy}
          onClick={() => act({ kind: "maintenance", on: true })}
        >
          検修に入れる
        </button>
        <button
          type="button"
          disabled={selected.length === 0 || p.busy}
          onClick={() => act({ kind: "maintenance", on: false })}
        >
          検修から出す
        </button>
      </div>
    </section>
  );
}

// コンテナ（FT-302）：コンテナ形式・個体の一覧と、積込・取卸・コンテナ車への積付け。
// 積付けはデッキ長・最大積載・荷重のかたよりを検査し、違反はエラーで何も変えない。
// 海上コンテナ（FT-307）：20ft・40ft・40ft 背高。コンテナ車の 40ft 対応・低床と、積んだ高さで通れる線路を出す。
// trace: FT-302, FT-307
import { useState } from "react";
import type {
  ContainerAction,
  ContainerEdit,
  ContainerKind,
  ContainerSize,
  ContainerSpec,
  ContainersView,
  ContainerTypeView,
  DeckView,
} from "../ipc";

type Props = {
  view: ContainersView;
  busy: boolean;
  onEdit: (e: ContainerEdit, ok: string) => void;
};

/** デッキの図：コンテナを長さの比で並べる */
export function DeckBar({ deck }: { deck: DeckView }) {
  const denom = deck.deck_m > 0 ? deck.deck_m : 1;
  return (
    <div
      aria-label={`${deck.code} のデッキ`}
      style={{
        position: "relative",
        height: 14,
        width: 200,
        background: "#eceff1",
        border: "1px solid #b0bec5",
      }}
    >
      {deck.items.map(([id, number, start, len]) => (
        <div
          key={id}
          title={number}
          style={{
            position: "absolute",
            left: `${(start / denom) * 100}%`,
            width: `${(len / denom) * 100}%`,
            top: 1,
            bottom: 1,
            background: "#5c6bc0",
            borderRadius: 2,
          }}
        />
      ))}
    </div>
  );
}

/** コンテナ車の設備（「、40ft 対応・低床」など）。一般のコンテナ車なら空 */
function equipment(d: DeckView): string {
  const x = [d.ft40_ok ? "40ft 対応" : "", d.low_floor ? "低床" : ""].filter(Boolean);
  return x.length > 0 ? `、${x.join("・")}` : "";
}

/** 必須数値入力：空や非有限数は -1 にしてバックエンドの E-VEH-309 で日本語検証する */
function parseReqNum(s: string): number {
  const t = s.trim();
  if (t === "") return -1;
  const n = Number(t);
  return Number.isFinite(n) ? n : -1;
}

function TypeEditor({
  view,
  t,
  busy,
  onEdit,
}: {
  view: ContainersView;
  t: ContainerTypeView | null;
  busy: boolean;
  onEdit: Props["onEdit"];
}) {
  const s = t?.spec;
  const [name, setName] = useState(t?.name ?? "");
  const [size, setSize] = useState<ContainerSize>(s?.size ?? "ft12");
  const [kind, setKind] = useState<ContainerKind>(s?.kind ?? "dry");
  const [tare, setTare] = useState(String(s?.tare_t ?? 1.6));
  const [maxLoad, setMaxLoad] = useState(String(s?.max_load_t ?? 5));
  const [vol, setVol] = useState(String(s?.volume_m3 ?? 18.7));
  const [hazmat, setHazmat] = useState(s?.hazmat_ok ?? false);
  const [marine, setMarine] = useState(s?.marine ?? false);
  const [high, setHigh] = useState(s?.high_cube ?? false);
  const canMarine = size === "ft20" || size === "ft40";
  const isMarine = canMarine && marine;
  const spec: ContainerSpec = {
    size,
    kind,
    tare_t: parseReqNum(tare),
    max_load_t: parseReqNum(maxLoad),
    volume_m3: parseReqNum(vol),
    products: s?.products ?? [],
    owner: s?.owner ?? "railway",
    hazmat_ok: hazmat,
    high_cube: isMarine && size === "ft40" && high,
    marine: isMarine,
  };
  return (
    <div className="kr-form" aria-label={t ? `${t.name} の設定` : "新しいコンテナ形式"}>
      <label>
        名前
        <input
          aria-label="コンテナ形式の名前"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </label>
      <label>
        大きさ
        <select
          aria-label="大きさ"
          value={size}
          onChange={(e) => setSize(e.target.value as ContainerSize)}
        >
          {view.sizes.map(([code, label, len]) => (
            <option key={code} value={code}>
              {label}（{len.toFixed(2)} m）
            </option>
          ))}
        </select>
      </label>
      <label>
        種類
        <select
          aria-label="種類"
          value={kind}
          onChange={(e) => setKind(e.target.value as ContainerKind)}
        >
          {view.kinds.map(([code, label]) => (
            <option key={code} value={code}>
              {label}
            </option>
          ))}
        </select>
      </label>
      <label>
        自重 t
        <input aria-label="自重" value={tare} onChange={(e) => setTare(e.target.value)} />
      </label>
      <label>
        最大積載 t
        <input
          aria-label="コンテナの最大積載"
          value={maxLoad}
          onChange={(e) => setMaxLoad(e.target.value)}
        />
      </label>
      <label>
        容積 m³
        <input aria-label="コンテナの容積" value={vol} onChange={(e) => setVol(e.target.value)} />
      </label>
      <label>
        <input type="checkbox" checked={hazmat} onChange={(e) => setHazmat(e.target.checked)} />
        危険物を積める
      </label>
      {canMarine ? (
        <label>
          <input type="checkbox" checked={marine} onChange={(e) => setMarine(e.target.checked)} />
          海上コンテナ（高さ 2.59 m）
        </label>
      ) : null}
      {isMarine && size === "ft40" ? (
        <label>
          <input type="checkbox" checked={high} onChange={(e) => setHigh(e.target.checked)} />
          背高（高さ 2.90 m。低床のコンテナ車にだけ積める）
        </label>
      ) : null}
      <div className="kr-row">
        <button
          type="button"
          disabled={busy || name.trim() === ""}
          onClick={() =>
            onEdit(
              { op: "save_type", id: t?.id ?? null, name, spec },
              `コンテナ形式「${name}」を保存しました`,
            )
          }
        >
          {t ? "形式を保存" : "形式を作る"}
        </button>
        {t && t.count === 0 ? (
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              onEdit({ op: "delete_type", id: t.id }, `コンテナ形式「${t.name}」を消しました`)
            }
          >
            形式を消す
          </button>
        ) : null}
      </div>
    </div>
  );
}

export function ContainersPanel(p: Props) {
  const v = p.view;
  const [typeSel, setTypeSel] = useState<number | "new" | null>(null);
  const [sel, setSel] = useState<number[]>([]);
  const [filter, setFilter] = useState("");
  const [addType, setAddType] = useState<number | null>(null);
  const [addCount, setAddCount] = useState("5");
  const [product, setProduct] = useState("");
  const [tonnes, setTonnes] = useState("");
  const [wagon, setWagon] = useState<number | null>(null);
  const t = typeof typeSel === "number" ? (v.types.find((x) => x.id === typeSel) ?? null) : null;
  const shown = v.containers.filter(
    (c) =>
      filter === "" ||
      (filter === "on"
        ? c.location.kind === "on_wagon"
        : filter === "off"
          ? c.location.kind !== "on_wagon"
          : c.status === filter),
  );
  const shownMap = new Map(shown.map((c) => [c.id, c]));
  // 絞り込みで見えているコンテナだけを対象にし、チェックした順を保つ
  const selected = sel.flatMap((id) => {
    const c = shownMap.get(id);
    return c ? [c] : [];
  });
  const act = (a: ContainerAction, ok: string) => {
    if (selected.length > 0) p.onEdit({ op: "act", ids: selected.map((c) => c.id), action: a }, ok);
  };
  const toggle = (id: number) =>
    setSel((s) => (s.includes(id) ? s.filter((x) => x !== id) : [...s, id]));
  const tn = Number(tonnes);
  const tonnesOk = tonnes.trim() !== "" && Number.isFinite(tn) && tn > 0;
  const addCountTrim = addCount.trim();
  const addCountN = /^\d+$/.test(addCountTrim) ? Number(addCountTrim) : NaN;
  const addCountOk = Number.isSafeInteger(addCountN) && addCountN >= 1 && addCountN <= 500;
  const wagonId =
    wagon != null && v.decks.some((d) => d.wagon === wagon) ? wagon : (v.decks[0]?.wagon ?? null);
  const typeForAdd =
    addType != null && v.types.some((x) => x.id === addType) ? addType : (v.types[0]?.id ?? null);
  const prefixOf = (id: number | null) => {
    const name = v.types.find((x) => x.id === id)?.name ?? "C";
    return `${name.split("形")[0] ?? "C"}-`;
  };
  const nextStart = (prefix: string) => {
    let max = 0;
    for (const c of v.containers) {
      if (!c.number.startsWith(prefix)) continue;
      const tail = c.number.slice(prefix.length);
      if (/^\d+$/.test(tail)) max = Math.max(max, Number(tail));
    }
    return max + 1;
  };

  return (
    <section className="kr-track" aria-label="コンテナ">
      <h2>コンテナ形式（{v.types.length}）</h2>
      <div className="kr-row">
        <button
          type="button"
          disabled={p.busy}
          onClick={() => p.onEdit({ op: "add_samples" }, "コンテナの見本を追加しました")}
        >
          見本を追加
        </button>
        <button type="button" onClick={() => setTypeSel("new")}>
          新しい形式
        </button>
      </div>
      {v.types.length > 0 ? (
        <table className="kr-table" aria-label="コンテナ形式の一覧">
          <thead>
            <tr>
              <th>形式</th>
              <th>大きさ</th>
              <th>種類</th>
              <th>最大積載</th>
              <th>個数</th>
            </tr>
          </thead>
          <tbody>
            {v.types.map((x) => (
              <tr key={x.id} className={x.id === typeSel ? "is-selected" : ""}>
                <td>
                  <button type="button" className="kr-link" onClick={() => setTypeSel(x.id)}>
                    {x.name}
                  </button>
                </td>
                <td>{x.size_label}</td>
                <td>{x.kind_label}</td>
                <td>{x.spec.max_load_t} t</td>
                <td>{x.count}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <p className="kr-muted">
          コンテナ形式がありません。「見本を追加」か「新しい形式」で作ってください。
        </p>
      )}
      {typeSel === "new" ? (
        <TypeEditor key="new" view={v} t={null} busy={p.busy} onEdit={p.onEdit} />
      ) : null}
      {t ? (
        <TypeEditor
          key={`${t.id}:${t.name}:${JSON.stringify(t.spec)}`}
          view={v}
          t={t}
          busy={p.busy}
          onEdit={p.onEdit}
        />
      ) : null}
      {t ? (
        <p className="kr-small">運べる品目：{t.carries.map(([, n]) => n).join("・") || "なし"}</p>
      ) : null}

      <h2>コンテナ（{v.containers.length}）</h2>
      <div className="kr-row">
        <select
          aria-label="足す形式"
          value={typeForAdd ?? ""}
          onChange={(e) => setAddType(Number(e.target.value))}
        >
          {v.types.map((x) => (
            <option key={x.id} value={x.id}>
              {x.name}
            </option>
          ))}
        </select>
        <input
          aria-label="足す個数"
          value={addCount}
          onChange={(e) => setAddCount(e.target.value)}
          style={{ width: 48 }}
        />
        <button
          type="button"
          disabled={p.busy || typeForAdd == null || !addCountOk}
          onClick={() => {
            const prefix = prefixOf(typeForAdd);
            p.onEdit(
              {
                op: "add",
                type_id: typeForAdd!,
                prefix,
                start: nextStart(prefix),
                count: addCountN,
              },
              `コンテナを ${addCountN} 個足しました`,
            );
          }}
        >
          個体を足す
        </button>
        <select
          aria-label="コンテナを絞る"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        >
          <option value="">すべて</option>
          <option value="empty">空</option>
          <option value="loaded">積載</option>
          <option value="on">貨車の上</option>
          <option value="off">貨車の外</option>
        </select>
      </div>
      {shown.length > 0 ? (
        <table className="kr-table" aria-label="コンテナの一覧">
          <thead>
            <tr>
              <th />
              <th>番号</th>
              <th>形式</th>
              <th>状態</th>
              <th>場所</th>
              <th>積荷</th>
              <th>総重量</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((c) => (
              <tr key={c.id}>
                <td>
                  <input
                    type="checkbox"
                    aria-label={`${c.number} を選ぶ`}
                    checked={sel.includes(c.id)}
                    onChange={() => toggle(c.id)}
                  />
                </td>
                <td>{c.number}</td>
                <td>
                  {c.size_label} {c.kind_label}
                </td>
                <td>{c.status_label}</td>
                <td>{c.location_label}</td>
                <td>{c.load ? `${c.product_name ?? c.load.product} ${c.load.tonnes} t` : "—"}</td>
                <td>{c.gross_t.toFixed(1)} t</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <p className="kr-muted">該当するコンテナがありません。</p>
      )}
      <p className="kr-small">選んだコンテナ：{selected.length}（積付けは選んだ順に後ろへ）</p>
      <div className="kr-row">
        <select
          aria-label="コンテナに積む品目"
          value={product}
          onChange={(e) => setProduct(e.target.value)}
        >
          <option value="">（品目を選ぶ）</option>
          {v.products.map(([id, name]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
        <input
          aria-label="コンテナに積む量 t"
          placeholder="t"
          value={tonnes}
          onChange={(e) => setTonnes(e.target.value)}
          style={{ width: 56 }}
        />
        <button
          type="button"
          disabled={p.busy || selected.length === 0 || product === "" || !tonnesOk}
          onClick={() => act({ kind: "load", product, tonnes: tn }, "コンテナに積みました")}
        >
          コンテナに積込
        </button>
        <button
          type="button"
          disabled={p.busy || selected.length === 0}
          onClick={() => act({ kind: "unload" }, "コンテナから取り卸しました")}
        >
          コンテナから取卸
        </button>
      </div>
      <div className="kr-row">
        <select
          aria-label="積付ける貨車"
          value={wagonId ?? ""}
          onChange={(e) => setWagon(Number(e.target.value))}
        >
          {v.decks.map((d) => (
            <option key={d.wagon} value={d.wagon}>
              {d.code}（{d.items.length} 個、{d.used_m.toFixed(1)}/{d.deck_m} m{equipment(d)}）
            </option>
          ))}
        </select>
        <button
          type="button"
          disabled={p.busy || selected.length === 0 || wagonId == null}
          onClick={() => act({ kind: "stow", wagon: wagonId! }, "コンテナ車に積付けました")}
        >
          貨車に積付け
        </button>
        <button
          type="button"
          disabled={p.busy || selected.length === 0}
          onClick={() => act({ kind: "unstow" }, "コンテナ車から降ろしました")}
        >
          貨車から降ろす
        </button>
        <button
          type="button"
          disabled={p.busy || selected.length === 0}
          onClick={() => {
            p.onEdit(
              { op: "delete", ids: selected.map((c) => c.id) },
              `コンテナを ${selected.length} 個消しました`,
            );
            setSel([]);
          }}
        >
          消す
        </button>
      </div>

      <h2>コンテナ車の積付け（{v.decks.length}）</h2>
      {v.decks.length === 0 ? (
        <p className="kr-muted">コンテナ車がありません（貨車の区分を「コキ」にした形式の個体）。</p>
      ) : (
        <table className="kr-table" aria-label="コンテナ車の積付け">
          <thead>
            <tr>
              <th>貨車</th>
              <th>デッキ</th>
              <th>長さ</th>
              <th>重さ</th>
              <th>かたより</th>
              <th title="レール面からの高さ。四角いコンテナの角の余裕 0.3 m を含む">積んだ高さ</th>
              <th>編成</th>
            </tr>
          </thead>
          <tbody>
            {v.decks.map((d) => (
              <tr key={d.wagon}>
                <td>
                  {d.code}
                  {equipment(d) ? (
                    <span className="kr-small"> {equipment(d).replace("、", "")}</span>
                  ) : null}
                </td>
                <td>
                  <DeckBar deck={d} />
                </td>
                <td>
                  {d.used_m.toFixed(1)} / {d.deck_m} m
                </td>
                <td>
                  {d.gross_t.toFixed(1)} / {d.max_payload_t} t
                </td>
                <td>{d.offset_m.toFixed(2)} m</td>
                <td>
                  {d.loaded_height_m != null
                    ? `${d.loaded_height_m.toFixed(2)} m（${d.clearance ?? ""}）`
                    : "—"}
                </td>
                <td>{d.consist_label ?? "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

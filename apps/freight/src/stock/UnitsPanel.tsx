// 車両個体の一覧（VEH-014、T-307）：追加・番号の変更・削除と、選んだ個体からの編成の作成。
// trace: T-307, FT-002
import { useState } from "react";
import type { AddUnitsInput, ConsistView, TypeView, UnitView } from "../ipc";
import { CATEGORY_LABEL } from "./format";

type Props = {
  units: UnitView[];
  types: TypeView[];
  consists: ConsistView[];
  busy: boolean;
  onAdd: (input: AddUnitsInput) => void;
  onRename: (id: number, code: string) => void;
  onDelete: (ids: number[]) => void;
  /** 選んだ個体（一覧の順）で編成を作る */
  onCreateConsist: (name: string, units: number[]) => void;
};

function CodeCell({ u, onRename }: { u: UnitView; onRename: Props["onRename"] }) {
  const [v, setV] = useState(u.code);
  const commit = () => {
    const c = v.trim();
    if (c && c !== u.code) onRename(u.id, c);
    else setV(u.code);
  };
  return (
    <input
      value={v}
      aria-label={`個体 ${u.code} の番号`}
      onChange={(e) => setV(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") commit();
        if (e.key === "Escape") setV(u.code);
      }}
    />
  );
}

export function UnitsPanel(p: Props) {
  const [sel, setSel] = useState<number[]>([]);
  const [typeId, setTypeId] = useState<string>("");
  const [prefix, setPrefix] = useState("");
  const [start, setStart] = useState("1");
  const [count, setCount] = useState("1");
  const [name, setName] = useState("");
  const consistName = (id: number | null) =>
    id === null ? "" : (p.consists.find((c) => c.id === id)?.name ?? "");
  const toggle = (id: number) =>
    setSel((s) => (s.includes(id) ? s.filter((x) => x !== id) : [...s, id]));
  const selected = p.units.filter((u) => sel.includes(u.id));
  const freeSelected = selected.filter((u) => u.consist_id === null);
  const n = Number(count);
  const st = Number(start);
  const addOk =
    typeId !== "" && Number.isInteger(n) && n >= 1 && n <= 200 && Number.isInteger(st) && st >= 0;

  return (
    <section className="kr-track" aria-label="個体">
      <h2>個体（{p.units.length}）</h2>
      <div className="kr-form">
        <label>
          形式
          <select
            aria-label="追加する形式"
            value={typeId}
            onChange={(e) => setTypeId(e.target.value)}
          >
            <option value="">（形式を選ぶ）</option>
            {p.types.map((t) => (
              <option key={t.id} value={t.id}>
                {t.data.name}
              </option>
            ))}
          </select>
        </label>
        <label>
          番号の頭
          <input aria-label="番号の頭" value={prefix} onChange={(e) => setPrefix(e.target.value)} />
        </label>
        <label>
          最初の番号
          <input
            aria-label="最初の番号"
            type="number"
            min={0}
            value={start}
            onChange={(e) => setStart(e.target.value)}
          />
        </label>
        <label>
          個数
          <input
            aria-label="個数"
            type="number"
            min={1}
            max={200}
            value={count}
            onChange={(e) => setCount(e.target.value)}
          />
        </label>
      </div>
      <button
        type="button"
        disabled={!addOk || p.busy}
        onClick={() => p.onAdd({ type_id: Number(typeId), prefix, start: st, count: n })}
      >
        個体を追加
      </button>
      {p.units.length === 0 ? (
        <p className="kr-muted">個体がありません。形式を選んで追加してください。</p>
      ) : (
        <table className="kr-table" aria-label="個体の一覧">
          <thead>
            <tr>
              <th />
              <th>番号</th>
              <th>形式</th>
              <th>区分</th>
              <th>編成</th>
            </tr>
          </thead>
          <tbody>
            {p.units.map((u) => (
              <tr key={u.id}>
                <td>
                  <input
                    type="checkbox"
                    aria-label={`${u.code} を選ぶ`}
                    checked={sel.includes(u.id)}
                    onChange={() => toggle(u.id)}
                  />
                </td>
                <td>
                  <CodeCell key={u.code} u={u} onRename={p.onRename} />
                </td>
                <td>{u.type_name}</td>
                <td>{CATEGORY_LABEL[u.category] ?? u.category}</td>
                <td>{consistName(u.consist_id)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <p className="kr-small">選んだ個体：{selected.length}</p>
      <div className="kr-row">
        <button
          type="button"
          disabled={selected.length === 0 || p.busy}
          onClick={() => {
            p.onDelete(selected.map((u) => u.id));
            setSel([]);
          }}
        >
          選んだ個体を消す
        </button>
      </div>
      <div className="kr-row">
        <input
          aria-label="新しい編成の名前"
          placeholder="新しい編成の名前"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <button
          type="button"
          disabled={freeSelected.length === 0 || name.trim() === "" || p.busy}
          title="編成に入っていない、選んだ個体を一覧の順に並べます"
          onClick={() => {
            p.onCreateConsist(
              name.trim(),
              freeSelected.map((u) => u.id),
            );
            setSel([]);
            setName("");
          }}
        >
          選んだ個体で編成を作る
        </button>
      </div>
    </section>
  );
}

// 縦断の VIP の一覧と、制約違反・注意（右パネル、T-106・T-107）。
// trace: T-106, T-107
import { useEffect, useState } from "react";
import type { ProfileView, VipInput } from "../ipc";

export interface VipListProps {
  view: ProfileView | null;
  onChange: (vips: VipInput[]) => void;
}

function NumInput({ value, label, allowEmpty, onCommit }: { value: number | null; label: string; allowEmpty?: boolean; onCommit: (v: number | null) => void }) {
  const fmt = (v: number | null) => (v === null ? "" : String(v));
  const [text, setText] = useState(fmt(value));
  const [bad, setBad] = useState(false);
  useEffect(() => {
    setText(fmt(value));
    setBad(false);
  }, [value]);
  const commit = () => {
    const t = text.trim().replace(/[０-９．－]/g, (c) => (c === "－" ? "-" : String.fromCharCode(c.charCodeAt(0) - 0xfee0)));
    if (t === "" && allowEmpty) {
      setBad(false);
      if (value !== null) onCommit(null);
      return;
    }
    const n = Number(t);
    if (t === "" || !Number.isFinite(n) || (allowEmpty && n <= 0)) {
      setBad(true);
      return;
    }
    setBad(false);
    if (n !== value) onCommit(n);
  };
  return (
    <input
      type="text"
      inputMode="decimal"
      aria-label={label}
      aria-invalid={bad}
      className="kr-radius"
      value={text}
      placeholder={allowEmpty ? "なし" : undefined}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
    />
  );
}

export function VipList({ view, onChange }: VipListProps) {
  if (!view) return null;
  const set = (i: number, patch: Partial<VipInput>) => onChange(view.vips.map((v, k) => (k === i ? { ...v, ...patch } : v)));
  return (
    <section className="kr-track" aria-label="縦断の変化点">
      <h2>縦断（VIP）</h2>
      <table className="kr-ip-table">
        <thead>
          <tr>
            <th>VIP</th>
            <th>距離 m</th>
            <th title="施工基面高 [m]">高さ m</th>
            <th title="縦曲線半径 [m]。空欄なら縦曲線なし">Rv</th>
            <th title="次の VIP までの勾配">勾配</th>
          </tr>
        </thead>
        <tbody>
          {view.vips.map((v, i) => {
            const g = view.grades[i];
            const end = i === 0 || i === view.vips.length - 1;
            return (
              <tr key={i} data-testid={`vip-${i + 1}`}>
                <td>{i + 1}</td>
                <td>{v.s_m.toFixed(0)}</td>
                <td>
                  <NumInput value={v.z_m} label={`VIP ${i + 1} の高さ`} onCommit={(z) => z !== null && set(i, { z_m: z })} />
                </td>
                <td>{end ? "—" : <NumInput value={v.rv_m} label={`VIP ${i + 1} の縦曲線半径`} allowEmpty onCommit={(r) => set(i, { rv_m: r })} />}</td>
                <td>{g ? `${g.permil.toFixed(1)}‰` : "—"}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {view.notes.map((n, i) => (
        <p key={i} className="kr-warn kr-small">
          {n}
        </p>
      ))}
      {view.violations.length > 0 ? (
        <ul className="kr-issues" aria-label="制約違反">
          {view.violations.map((s, k) => (
            <li key={k} className={s.error ? "ng" : "kr-warn"}>
              {s.error ? "エラー：" : "注意："}
              {s.message}
            </li>
          ))}
        </ul>
      ) : (
        <p className="ok kr-small">制約違反はありません</p>
      )}
    </section>
  );
}

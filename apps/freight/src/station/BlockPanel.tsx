// 駅間の閉塞（T-211）：この駅につながる駅間区間と、区間ごとの閉塞方式（既定は複線＝自動閉塞、
// 単線＝単線自動閉塞）。票券は通票の授受時間も決める。
// trace: T-211
import { useEffect, useState } from "react";
import type { BlockMethodCode, SectionView, SetBlockInput } from "../ipc";

type Props = {
  sections: SectionView[];
  busy: boolean;
  onSet: (input: SetBlockInput) => void;
};

const DEFAULT = "";

function SectionRow({ s, busy, onSet }: { s: SectionView; busy: boolean; onSet: Props["onSet"] }) {
  const [ex, setEx] = useState(String(s.exchange_s));
  useEffect(() => setEx(String(s.exchange_s)), [s.key, s.exchange_s]);
  const defLabel = s.options.find((o) => o.code === s.default_method)?.label ?? s.default_method;
  const exNum = Number(ex);
  const exOk = ex.trim() !== "" && Number.isFinite(exNum) && exNum >= 0 && exNum <= 600;
  return (
    <li data-testid={`block-${s.key}`}>
      <div>
        <strong>{s.name}</strong>
        <span className="kr-small">
          {" "}
          {s.double ? `複線（この線は ${s.direction ?? "—"}）` : "単線"}・
          {(s.length_m / 1000).toFixed(1)} km
        </span>
      </div>
      <label>
        閉塞方式
        <select
          aria-label={`${s.name} の閉塞方式`}
          disabled={busy}
          value={s.configured ? s.method : DEFAULT}
          onChange={(e) => {
            const v = e.target.value as BlockMethodCode | "";
            onSet(v === DEFAULT ? { key: s.key, method: null } : { key: s.key, method: v });
          }}
        >
          <option value={DEFAULT}>既定（{defLabel}）</option>
          {s.options.map((o) => (
            <option key={o.code} value={o.code}>
              {o.label}
            </option>
          ))}
        </select>
      </label>
      {s.method === "token" ? (
        <label>
          通票の授受時間（秒）
          <input
            aria-label={`${s.name} の授受時間`}
            inputMode="decimal"
            disabled={busy}
            aria-invalid={!exOk}
            value={ex}
            onChange={(e) => setEx(e.target.value)}
            onBlur={() => {
              if (exOk && exNum !== s.exchange_s)
                onSet({ key: s.key, method: "token", exchange_s: exNum });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && exOk && exNum !== s.exchange_s) {
                onSet({ key: s.key, method: "token", exchange_s: exNum });
              }
            }}
          />
        </label>
      ) : null}
      {!exOk && s.method === "token" ? <p className="kr-warn">授受時間は 0〜600 秒です。</p> : null}
      <p className="kr-small">占有時間：{s.headway}</p>
    </li>
  );
}

/** 右パネル：駅間の閉塞 */
export function BlockPanel({ sections, busy, onSet }: Props) {
  return (
    <section className="kr-track" aria-label="駅間の閉塞">
      <h2>駅間の閉塞（{sections.length}）</h2>
      {sections.length === 0 ? (
        <p className="kr-small">この駅につながる駅間区間はありません。</p>
      ) : (
        <ul className="kr-issues kr-issue-links">
          {sections.map((s) => (
            <SectionRow key={s.key} s={s} busy={busy} onSet={onSet} />
          ))}
        </ul>
      )}
      <p className="kr-small">
        単線では、どの方式でも同時に一方向の進路しか開きません（方向てこ・通票）。自動閉塞は複線の駅間だけで選べます。
      </p>
    </section>
  );
}

// 変更案の比較と、採用・一部採用・却下（T-508、DES-09 §6.2・DES-06 §11）。
// trace: T-508
import { useEffect, useMemo, useRef, useState } from "react";
import type { DiagramView, Proposal } from "../ipc";
import { fmtSec, SOLVERS } from "./AdjustPanel";
import { fmtShift, trainDiff } from "./proposal";

/** はじめに並べる列車の数 */
const ROWS = 60;

export function ProposalPanel(p: {
  view: DiagramView;
  proposals: Proposal[];
  /** 見ている案 */
  current: Proposal;
  /** 採用する列車 */
  picked: ReadonlySet<number>;
  /** 図に重ねている */
  compare: boolean;
  /** 案を作った後にダイヤが変わった */
  stale: boolean;
  busy: boolean;
  onCurrent: (id: number) => void;
  onPicked: (ids: Set<number>) => void;
  onCompare: (on: boolean) => void;
  onAccept: (trains: number[] | null) => void;
  /** null なら全部 */
  onReject: (id: number | null) => void;
  onTrain: (id: number) => void;
}) {
  const { current: c, view } = p;
  const [rows, setRows] = useState(ROWS);
  const box = useRef<HTMLElement>(null);
  useEffect(() => {
    setRows(ROWS);
    // 戻り値を返さない（WebView2 の scrollIntoView は Promise を返す）
    void box.current?.scrollIntoView?.({ block: "start" });
  }, [c.id]);
  const now = useMemo(() => new Map(view.trains.map((t) => [t.id, t])), [view.trains]);
  const list = useMemo(
    () => [...c.trains].sort((a, b) => (c.late[b.id] ?? 0) - (c.late[a.id] ?? 0) || a.id - b.id),
    [c],
  );
  const n = c.trains.filter((t) => p.picked.has(t.id)).length;
  const all = c.trains.length > 0 && n === c.trains.length;
  const r = c.report;
  const at = p.proposals.findIndex((x) => x.id === c.id) + 1;
  const off = p.busy || p.stale;
  return (
    <section ref={box} aria-label="変更案" className="kr-track kr-proposals">
      <h2>変更案（{p.proposals.length}）</h2>
      <p className="kr-small">
        ダイヤはまだ変えていません。案を選ぶと図に重ねます（灰色が今のスジ）。いまの競合は{" "}
        {view.conflicts.length} 件です。
      </p>
      {p.stale ? (
        <p className="kr-warn">
          案を作った後にダイヤが変わったので、採用できません。「元に戻す」で戻すか、もう一度「自動調整」をしてください。
        </p>
      ) : null}
      <table className="kr-table" aria-label="変更案の比較">
        <thead>
          <tr>
            <th>案</th>
            <th>作り方</th>
            <th title="影響の大きさ。小さいほど良い">J</th>
            <th>遅れの合計</th>
            <th>最大の遅れ</th>
            <th>延びた停車</th>
            <th>運転停車</th>
            <th>番線変更</th>
            <th>変わる列車</th>
            <th>残る競合</th>
          </tr>
        </thead>
        <tbody>
          {p.proposals.map((x, i) => (
            <tr key={x.id} className={x.id === c.id ? "is-selected" : ""}>
              <td>
                <button
                  type="button"
                  className="kr-link"
                  aria-pressed={x.id === c.id}
                  onClick={() => p.onCurrent(x.id)}
                >
                  案{i + 1}
                </button>
                {x.recommended ? " ★推奨" : ""}
              </td>
              <td>
                {x.title}
                {x.relaxed.length > 0 ? "（対策あり）" : ""}
              </td>
              <td>{x.metrics.j.toFixed(1)}</td>
              <td>{fmtSec(x.metrics.delay_s)}</td>
              <td>{fmtSec(x.metrics.max_delay_s)}</td>
              <td>{fmtSec(x.metrics.extra_dwell_s)}</td>
              <td>+{x.metrics.new_stops}</td>
              <td>{x.metrics.track_changes}</td>
              <td>{x.metrics.changed} 本</td>
              <td className={x.conflicts.length > 0 ? "kr-error" : ""}>{x.conflicts.length}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="kr-row">
        <button type="button" disabled={off} onClick={() => p.onAccept(null)}>
          案{at}を採用
        </button>
        <button
          type="button"
          disabled={off || n === 0 || all}
          title="下の表で選んだ列車だけを変えます。競合は採用した後に調べ直します"
          onClick={() => p.onAccept(c.trains.filter((t) => p.picked.has(t.id)).map((t) => t.id))}
        >
          選んだ {n} 本だけ採用
        </button>
        <button type="button" disabled={p.busy} onClick={() => p.onReject(c.id)}>
          案{at}を却下
        </button>
        {p.proposals.length > 1 ? (
          <button type="button" disabled={p.busy} onClick={() => p.onReject(null)}>
            すべて却下
          </button>
        ) : null}
        <label className="kr-check">
          <input
            type="checkbox"
            checked={p.compare}
            disabled={p.stale}
            onChange={(e) => p.onCompare(e.target.checked)}
          />
          図に重ねる
        </label>
      </div>
      <p className="kr-small">
        計算 {((r.elapsed_ms ?? 0) / 1000).toFixed(1)} 秒
        {r.solver ? `（${SOLVERS[r.solver] ?? r.solver}を ${r.milps ?? 0} 回使用）` : ""}
        {r.optimal ? "、これより良い案はないことを確認" : ""}
        {r.stopped ? "（途中で止めた時点の案）" : ""}
      </p>
      {c.relaxed.length > 0 ? (
        <p className="kr-warn">この案の前提：{c.relaxed.join("、")}</p>
      ) : null}
      <table className="kr-table" aria-label="変わる列車">
        <thead>
          <tr>
            <th>
              <input
                type="checkbox"
                aria-label="すべての列車"
                checked={all}
                onChange={() => p.onPicked(new Set(all ? [] : c.trains.map((t) => t.id)))}
              />
            </th>
            <th>列車</th>
            <th>終着の遅れ</th>
            <th>変更点（今 → 案）</th>
          </tr>
        </thead>
        <tbody>
          {list.slice(0, rows).map((t) => {
            const old = now.get(t.id);
            const late = c.late[t.id] ?? 0;
            return (
              <tr key={t.id}>
                <td>
                  <input
                    type="checkbox"
                    aria-label={`列車 ${t.number} を採用`}
                    checked={p.picked.has(t.id)}
                    onChange={() => {
                      const s = new Set(p.picked);
                      if (!s.delete(t.id)) s.add(t.id);
                      p.onPicked(s);
                    }}
                  />
                </td>
                <td>
                  <button type="button" className="kr-link" onClick={() => p.onTrain(t.id)}>
                    {t.number}
                  </button>
                </td>
                <td>{late > 0 ? fmtShift(late) : "なし"}</td>
                <td>
                  {(old ? trainDiff(old, t, view.stations) : []).map((x, i) => (
                    <div key={i}>{x}</div>
                  ))}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {list.length > rows ? (
        <button type="button" onClick={() => setRows(list.length)}>
          残りの {list.length - rows} 本も表示
        </button>
      ) : null}
      <details>
        <summary>この案の決め方</summary>
        <ol>
          {r.steps.map((s, i) => (
            <li key={i}>{s}</li>
          ))}
        </ol>
      </details>
    </section>
  );
}

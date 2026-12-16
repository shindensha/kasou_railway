// 選んだ確定した線路（右パネル、M2 の仕上げ）：詳細、編集・削除・追従の解除・渡り線・分岐器の番数。
// trace: T-111, T-112, T-115
import { useState } from "react";
import type { CrossoverInput, SegDetail } from "../ipc";

const CLEARANCE_LABEL: Record<string, string> = {
  "": "既定（トンネルは狭小）",
  reduced: "狭小",
  standard: "標準",
  large: "大形",
};

export interface SegmentPanelProps {
  detail: SegDetail;
  /** 渡り線の相手にできる線路（同じ組の線路と、近くの線路） */
  neighbors: number[];
  busy: boolean;
  onEdit: () => void;
  onDelete: () => void;
  onDetach: () => void;
  onCrossover: (c: CrossoverInput) => void;
  onSwitchNumber: (node: number, n: number) => void;
  onClose: () => void;
}

const CLASS: Record<string, string> = {
  main: "本線",
  submain: "副本線",
  siding: "側線",
  depot: "車両基地",
};

export function SegmentPanel(p: SegmentPanelProps) {
  const d = p.detail;
  const [to, setTo] = useState<number | null>(p.neighbors[0] ?? null);
  const target = to !== null && p.neighbors.includes(to) ? to : (p.neighbors[0] ?? null);
  const [at, setAt] = useState(String(Math.round(d.length_m / 2)));
  const [reverse, setReverse] = useState(false);
  const [num, setNum] = useState("10");
  const crossover = () => {
    const at_m = Number(at);
    const number = Number(num);
    if (target === null || !(at_m > 0 && at_m < d.length_m) || !(number >= 4 && number <= 40))
      return;
    p.onCrossover({ from: d.id, to: target, at_m, reverse, number });
  };
  return (
    <section className="kr-track" aria-label="選んだ線路">
      <h2>線路 {d.id}</h2>
      <dl className="kv">
        <dt>延長</dt>
        <dd>{(d.length_m / 1000).toFixed(3)} km</dd>
        <dt>線種</dt>
        <dd>{CLASS[d.class] ?? d.class}</dd>
        <dt>軌間・電化</dt>
        <dd>
          {d.attrs.gauges}mm・
          {d.attrs.electrification === "none" ? "非電化" : d.attrs.electrification}
          {d.attrs.dead_section ? `・デッドセクション（${d.attrs.dead_section}）` : ""}
        </dd>
        <dt>建築限界・軸重</dt>
        <dd data-testid="seg-clearance">
          {CLEARANCE_LABEL[d.attrs.clearance ?? ""] ?? d.attrs.clearance}・許容軸重{" "}
          {d.attrs.max_axle_load_t != null
            ? `${d.attrs.max_axle_load_t} t`
            : `${d.class === "siding" || d.class === "depot" ? 16 : 18} t（既定）`}
        </dd>
        {d.parent !== null ? (
          <>
            <dt>並行線</dt>
            <dd>
              線路 {d.parent} に追従（{d.offset_m > 0 ? "左" : "右"}{" "}
              {Math.abs(d.offset_m).toFixed(1)}m）
            </dd>
          </>
        ) : d.children.length > 0 ? (
          <>
            <dt>並行線</dt>
            <dd>線路 {d.children.join("・")} が追従</dd>
          </>
        ) : null}
        <dt>路線</dt>
        <dd>{d.lines.length ? d.lines.map((l) => `路線 ${l}`).join("・") : "なし"}</dd>
      </dl>
      {d.switches.map(([node, n]) => (
        <div className="row" key={node}>
          分岐器 {node}：
          <select
            aria-label={`分岐器 ${node} の番数`}
            value={n}
            onChange={(e) => p.onSwitchNumber(node, Number(e.target.value))}
          >
            {[8, 10, 12, 16, 20, 38].map((x) => (
              <option key={x} value={x}>
                {x}番
              </option>
            ))}
          </select>
        </div>
      ))}
      <div className="row">
        <button
          type="button"
          disabled={p.busy || d.parent !== null}
          title={
            d.parent !== null ? "並行線は親の線路を編集するか、追従を解除してください" : undefined
          }
          onClick={p.onEdit}
        >
          編集する
        </button>
        {d.parent !== null ? (
          <button type="button" disabled={p.busy} onClick={p.onDetach}>
            追従を解除
          </button>
        ) : null}
        <button type="button" className="danger" disabled={p.busy} onClick={p.onDelete}>
          {d.children.length ? "並行線ごと削除" : "削除"}
        </button>
        <button type="button" onClick={p.onClose}>
          閉じる
        </button>
      </div>
      {p.neighbors.length > 0 ? (
        <details>
          <summary>渡り線を置く</summary>
          <div className="kr-form">
            <label>
              渡る先
              <select
                aria-label="渡る先の線路"
                value={target ?? ""}
                onChange={(e) => setTo(Number(e.target.value))}
              >
                {p.neighbors.map((n) => (
                  <option key={n} value={n}>
                    線路 {n}
                  </option>
                ))}
              </select>
            </label>
            <label>
              位置
              <input
                aria-label="渡り線の位置"
                className="kr-radius"
                value={at}
                onChange={(e) => setAt(e.target.value)}
              />
              m
            </label>
            <label>
              番数
              <input
                aria-label="渡り線の番数"
                className="kr-radius"
                value={num}
                onChange={(e) => setNum(e.target.value)}
              />
            </label>
            <label>
              <input
                type="checkbox"
                checked={reverse}
                onChange={(e) => setReverse(e.target.checked)}
              />{" "}
              逆向き（b→a に走る列車用）
            </label>
          </div>
          <p className="kr-muted kr-small">
            両渡りにするには、向きを変えてもう1組置きます。渡り線を置くと、並行線の追従は解除されます。
          </p>
          <button type="button" disabled={p.busy} onClick={crossover}>
            渡り線を置く
          </button>
        </details>
      ) : null}
    </section>
  );
}

// 線形の下書きの IP 一覧（T-105）。半径（自動・手動）・緩和曲線・接線長・曲線長と問題を表示する。
// trace: T-105
import { useEffect, useState } from "react";
import type { AlignView } from "../ipc";
import { parseRadius, type DraftAction, type DraftIp } from "./draft";

export interface TrackPanelProps {
  ips: readonly DraftIp[];
  view: AlignView | null;
  error: string | null;
  dispatch: (a: DraftAction) => void;
  /** 線数（T-111） */
  trackCount: 1 | 2 | 4;
  onTrackCount: (n: 1 | 2 | 4) => void;
  /** 確定できるか。できなければ理由 */
  commitBlock: string | null;
  committing: boolean;
  onCommit: () => void;
  /** 自動ルート候補（T-113） */
  onFindRoutes: () => void;
  finding: boolean;
  /** 道具：線を引く・確定した線路を選ぶ */
  tool?: "draw" | "select";
  onTool?: (t: "draw" | "select") => void;
  /** 確定した線路を編集しているとき、その線路 */
  editingId?: number | null;
  onCancelEdit?: () => void;
  /** 動かせない IP（ほかの線路とつながっている端） */
  locked?: readonly boolean[];
  /** 始点・終点を既存の線路に分岐でつなぐ */
  connectStart?: number | null;
  connectEnd?: number | null;
}

function RadiusInput({
  value,
  auto,
  onCommit,
}: {
  value: number | null;
  /** 自動で決まった半径（空欄のとき灰色で見せる） */
  auto: number | undefined;
  onCommit: (r: number | null) => void;
}) {
  const [text, setText] = useState(value === null ? "" : String(value));
  const [bad, setBad] = useState(false);
  useEffect(() => {
    setText(value === null ? "" : String(value));
    setBad(false);
  }, [value]);
  const commit = () => {
    const r = parseRadius(text);
    if (r === undefined) {
      setBad(true);
      return;
    }
    setBad(false);
    onCommit(r);
  };
  return (
    <input
      type="text"
      inputMode="decimal"
      aria-label="半径"
      aria-invalid={bad}
      placeholder={auto !== undefined ? String(auto) : "自動"}
      title="空欄なら自動"
      className="kr-radius"
      value={text}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
    />
  );
}

export function TrackPanel({
  ips,
  view,
  error,
  dispatch,
  trackCount,
  onTrackCount,
  commitBlock,
  committing,
  onCommit,
  onFindRoutes,
  finding,
  tool = "draw",
  onTool,
  editingId = null,
  onCancelEdit,
  locked = [],
  connectStart = null,
  connectEnd = null,
}: TrackPanelProps) {
  const curveAt = new Map((view?.curves ?? []).map((c) => [c.ip, c]));
  const editing = editingId !== null;
  return (
    <section className="kr-track" aria-label="線形の下書き">
      {onTool ? (
        <div className="kr-seg" role="radiogroup" aria-label="道具">
          {(
            [
              ["draw", editing ? "線形を直す" : "線を引く"],
              ["select", "線路を選ぶ"],
            ] as const
          ).map(([k, l]) => (
            <button
              key={k}
              type="button"
              role="radio"
              aria-checked={tool === k}
              className={tool === k ? "is-active" : undefined}
              onClick={() => onTool(k)}
            >
              {l}
            </button>
          ))}
        </div>
      ) : null}
      <h2>{editing ? `線路 ${editingId} を編集中` : "線形の下書き"}</h2>
      <p className="kr-muted">
        {tool === "select"
          ? "確定した線路をクリックすると選べます。"
          : editing
            ? "IP（番号の付いた丸）はドラッグで動かせます。地図をクリックすると IP を足します。ほかの線路とつながっている端（灰色）は動かせません。"
            : "地図をクリックして IP（交点）を置きます。最初と最後の IP を確定した線路の上に置くと、分岐器でつなぎます。IP はドラッグで動かせます。半径 R が空欄なら自動です（灰色の数字）。「確定」で線路網に加えます（元に戻せます）。"}
      </p>
      {connectStart !== null || connectEnd !== null ? (
        <p className="kr-small" data-testid="connects">
          {connectStart !== null ? `始点を線路 ${connectStart} に分岐でつなぐ。` : ""}
          {connectEnd !== null ? `終点を線路 ${connectEnd} に分岐でつなぐ。` : ""}
        </p>
      ) : null}
      {ips.length === 0 ? (
        <p className="kr-muted">IP がありません。</p>
      ) : (
        <table className="kr-ip-table">
          <thead>
            <tr>
              <th>IP</th>
              <th title="空欄は自動（灰色の数字が自動で決めた半径）">R</th>
              <th title="緩和曲線長 [m]">緩和</th>
              <th>交角</th>
              <th title="接線長 [m]">TL</th>
              <th title="曲線長 [m]">CL</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {ips.map((p, i) => {
              const c = curveAt.get(i);
              const end = i === 0 || i === ips.length - 1;
              return (
                <tr key={`${i}-${p.lon}-${p.lat}`} data-testid={`ip-${i + 1}`}>
                  <td>{end ? (i === 0 ? "起点" : "終点") : i}</td>
                  <td>
                    {end ? (
                      "—"
                    ) : (
                      <RadiusInput
                        value={p.radius_m}
                        auto={c && p.radius_m === null ? c.radius_m : undefined}
                        onCommit={(r) => dispatch({ type: "setRadius", index: i, radius: r })}
                      />
                    )}
                  </td>
                  <td>
                    {end ? (
                      "—"
                    ) : (
                      <input
                        type="checkbox"
                        aria-label="緩和曲線"
                        checked={p.transition}
                        onChange={(e) =>
                          dispatch({
                            type: "setTransition",
                            index: i,
                            on: e.target.checked,
                          })
                        }
                      />
                    )}
                    {c && c.transition_m > 0 ? (
                      <span className="kr-muted"> {c.transition_m}</span>
                    ) : null}
                  </td>
                  <td>{c ? `${c.deflection_deg.toFixed(1)}°` : "—"}</td>
                  <td>{c ? c.tangent_len_m.toFixed(0) : "—"}</td>
                  <td>{c ? c.curve_len_m.toFixed(0) : "—"}</td>
                  <td>
                    <button
                      type="button"
                      aria-label={`IP ${i + 1} を削除`}
                      disabled={locked[i] === true}
                      title={locked[i] ? "ほかの線路とつながっている端は消せません" : undefined}
                      onClick={() => dispatch({ type: "remove", index: i })}
                    >
                      ×
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
      {view ? <p>延長 {(view.total_len_m / 1000).toFixed(3)} km</p> : null}
      {error ? (
        <p className="ng" role="status">
          {error}
        </p>
      ) : null}
      {view && view.issues.length > 0 ? (
        <ul className="kr-issues">
          {view.issues.map((s, k) => (
            <li key={k} className={s.error ? "ng" : "kr-warn"}>
              {s.error ? "エラー：" : "注意："}
              {s.message}
            </li>
          ))}
        </ul>
      ) : null}
      <div className="row">
        {editing ? null : (
          <label>
            線数{" "}
            <select
              aria-label="線数"
              value={trackCount}
              onChange={(e) => onTrackCount(Number(e.target.value) as 1 | 2 | 4)}
            >
              <option value={1}>単線</option>
              <option value={2}>複線</option>
              <option value={4}>複々線</option>
            </select>
          </label>
        )}
        <button
          type="button"
          className="primary"
          disabled={commitBlock !== null || committing}
          title={
            commitBlock ??
            (editing
              ? "線路の変更を保存します（元に戻せます）"
              : "線路網に加えます（元に戻せます）")
          }
          onClick={onCommit}
        >
          {committing ? (editing ? "保存中…" : "確定中…") : editing ? "変更を保存" : "確定"}
        </button>
        {editing ? (
          <button type="button" onClick={onCancelEdit}>
            編集をやめる
          </button>
        ) : null}
        <button
          type="button"
          disabled={ips.length < 2 || finding}
          title="置いた IP を始点・経由点・終点にして、地形から候補を探します"
          onClick={onFindRoutes}
        >
          {finding ? "探索中…" : "ルート候補"}
        </button>
        {editing ? null : (
          <button
            type="button"
            disabled={ips.length === 0}
            onClick={() => dispatch({ type: "clear" })}
          >
            すべて消す
          </button>
        )}
      </div>
      {commitBlock && ips.length >= 2 ? <p className="kr-muted kr-small">{commitBlock}</p> : null}
    </section>
  );
}

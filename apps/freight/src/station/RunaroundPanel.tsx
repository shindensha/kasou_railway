// 機回しの計算（駅モード、FT-009）：到着線・機回し線・編成を選び、手順と所要時間を出す。
// trace: FT-009
import { useState } from "react";
import type { RunaroundInput, RunaroundView, TrackView } from "../ipc";
import { trackName } from "./labels";

type Props = {
  tracks: TrackView[];
  consists: { id: number; name: string; length_m: number }[];
  busy: boolean;
  result: RunaroundView | null;
  error: string | null;
  onCompute: (i: RunaroundInput) => void;
};

const KIND: Record<RunaroundView["steps"][number]["kind"], string> = {
  work: "作業",
  route: "進路",
  move: "単機",
};

function fmtMinSec(s: number): string {
  const t = Math.round(s);
  return `${Math.floor(t / 60)}分${String(t % 60).padStart(2, "0")}秒`;
}

/** 機回し線の候補：用途に「機回し線」を持つ線路を先に */
function defaultRunaround(tracks: TrackView[], arrival: string): string {
  const ra = tracks.find((t) => t.uses.includes("runaround") && String(t.id) !== arrival);
  return ra ? String(ra.id) : "";
}

export function RunaroundPanel({ tracks, consists, busy, result, error, onCompute }: Props) {
  const [consist, setConsist] = useState("");
  const [arrival, setArrival] = useState("");
  const [runaround, setRunaround] = useState("");
  const [aToB, setAToB] = useState(true);
  if (tracks.length < 2) return null;
  const cid = consists.some((c) => String(c.id) === consist)
    ? consist
    : String(consists[0]?.id ?? "");
  const tOk = tracks.some((t) => String(t.id) === arrival);
  const raId = tracks.some((t) => String(t.id) === runaround && String(t.id) !== arrival)
    ? runaround
    : defaultRunaround(tracks, arrival);
  const ready = cid !== "" && tOk && raId !== "" && raId !== arrival;
  return (
    <section className="kr-track" aria-label="機回し">
      <h2>機回し</h2>
      <p className="kr-small">
        終端の駅で、到着した列車の機関車を反対側へ付け替えます。到着線と機回し線は両端で同じ分岐器に
        つながっている必要があります。単機の移動は 25 km/h
        以下で計算し、開放・進路・連結・ブレーキ試験の 時間を足します。
      </p>
      {consists.length === 0 ? (
        <p className="kr-muted">走れる編成がありません（「車両」で編成を作ってください）。</p>
      ) : (
        <>
          <div className="kr-form">
            <label>
              編成
              <select
                aria-label="機回しの編成"
                value={cid}
                onChange={(e) => setConsist(e.target.value)}
              >
                {consists.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}（{Math.round(c.length_m)} m）
                  </option>
                ))}
              </select>
            </label>
            <label>
              到着線
              <select
                aria-label="到着線"
                value={tOk ? arrival : ""}
                onChange={(e) => setArrival(e.target.value)}
              >
                <option value="">（選ぶ）</option>
                {tracks.map((t) => (
                  <option key={t.id} value={t.id}>
                    {trackName(t)}（{Math.round(t.length_m)} m）
                  </option>
                ))}
              </select>
            </label>
            <label>
              機回し線
              <select
                aria-label="機回し線"
                value={raId}
                onChange={(e) => setRunaround(e.target.value)}
              >
                <option value="">（選ぶ）</option>
                {tracks
                  .filter((t) => String(t.id) !== arrival)
                  .map((t) => (
                    <option key={t.id} value={t.id}>
                      {trackName(t)}（{Math.round(t.length_m)} m）
                    </option>
                  ))}
              </select>
            </label>
            <label>
              到着の向き
              <select
                aria-label="到着の向き"
                value={aToB ? "ab" : "ba"}
                onChange={(e) => setAToB(e.target.value === "ab")}
              >
                <option value="ab">線路の始点側から（a→b）</option>
                <option value="ba">線路の終点側から（b→a）</option>
              </select>
            </label>
          </div>
          <button
            type="button"
            disabled={busy || !ready}
            onClick={() =>
              onCompute({
                consist_id: Number(cid),
                arrival: Number(arrival),
                runaround: Number(raId),
                a_to_b: aToB,
              })
            }
          >
            機回しを計算する
          </button>
        </>
      )}
      {error ? <p className="kr-warn">{error}</p> : null}
      {result ? (
        <div aria-label="機回しの結果">
          <p>
            所要 <strong data-testid="runaround-total">{fmtMinSec(result.total_s)}</strong>
            <span className="kr-small">
              （機関車 {Math.round(result.loco_length_m)} m・車両 {Math.round(result.cars_length_m)}{" "}
              m）
            </span>
          </p>
          <table className="kr-table" aria-label="機回しの手順">
            <thead>
              <tr>
                <th>#</th>
                <th>種類</th>
                <th>手順</th>
                <th>距離</th>
                <th>時間</th>
              </tr>
            </thead>
            <tbody>
              {result.steps.map((s, i) => (
                <tr key={i}>
                  <td>{i + 1}</td>
                  <td>{KIND[s.kind]}</td>
                  <td>{s.label}</td>
                  <td>{s.kind === "move" ? `${Math.round(s.distance_m)} m` : ""}</td>
                  <td>{fmtMinSec(s.time_s)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {result.warnings.length > 0 ? (
            <ul className="kr-issues">
              {result.warnings.map((w, i) => (
                <li key={i} className="ng">
                  {w}
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}

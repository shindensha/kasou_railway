// 走行計算（T-304・FT-005）：編成を確定した路線に沿って走らせ、所要時分を出す。
// 駅の番線を経由でき（T-201）、ホームに停車させると有効長を調べる（T-202）。距離での停車もできる。
// trace: T-304, FT-005, T-201, T-202
import { useState } from "react";
import type { ConsistView, NetView, RunInput, RunView } from "../ipc";
import { fmt1, fmtDuration, parseStops } from "./format";

/** 経由・停車に選べる駅の番線とホーム */
export type StationTrackOption = { id: number; label: string };
export type PlatformOption = { id: number; segment: number; label: string };

type Props = {
  consists: ConsistView[];
  lines: NetView["lines"];
  /** 経由できる駅の線路 */
  tracks?: StationTrackOption[];
  /** 停車できるホーム */
  platforms?: PlatformOption[];
  busy: boolean;
  result: RunView | null;
  error: string | null;
  onRun: (input: RunInput) => void;
};

export function RunPanel(p: Props) {
  const runnable = p.consists.filter((c) => c.summary !== null);
  const [consist, setConsist] = useState<string>("");
  const [line, setLine] = useState<string>("");
  const [reverse, setReverse] = useState(false);
  const [propelling, setPropelling] = useState(false);
  const [stops, setStops] = useState("");
  const [via, setVia] = useState("");
  const [platform, setPlatform] = useState("");
  const [dwell, setDwell] = useState("60");
  const tracks = p.tracks ?? [];
  const platforms = p.platforms ?? [];
  const viaId = tracks.some((t) => String(t.id) === via) ? via : "";
  const pf = platforms.find((x) => String(x.id) === platform);
  const platformId = pf ? platform : "";
  const dwellN = dwell.trim() === "" ? NaN : Number(dwell);
  const dwellOk = Number.isFinite(dwellN) && dwellN >= 0;
  const cid = runnable.some((c) => String(c.id) === consist)
    ? consist
    : String(runnable[0]?.id ?? "");
  const lid = p.lines.some((l) => String(l.id) === line) ? line : String(p.lines[0]?.id ?? "");
  const parsed = parseStops(stops);
  const r = p.result;
  const total = r?.result.total_ms ?? null;
  const avg = total ? r!.result.length_m / 1000 / (total / 3_600_000) : null;
  return (
    <section className="kr-track" aria-label="走行計算">
      <h2>走行計算</h2>
      {runnable.length === 0 ? (
        <p className="kr-muted">走れる編成（動力車を含む編成）がありません。</p>
      ) : p.lines.length === 0 ? (
        <p className="kr-muted">確定した路線がありません。線路モードで線路を確定してください。</p>
      ) : (
        <>
          <div className="kr-form">
            <label>
              編成
              <select
                aria-label="走らせる編成"
                value={cid}
                onChange={(e) => setConsist(e.target.value)}
              >
                {runnable.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            </label>
            <label>
              路線
              <select
                aria-label="走らせる路線"
                value={lid}
                onChange={(e) => setLine(e.target.value)}
              >
                {p.lines.map((l) => (
                  <option key={l.id} value={l.id}>
                    {l.name}（{fmt1(l.length_m / 1000)} km）
                  </option>
                ))}
              </select>
            </label>
            <label>
              <input type="checkbox" checked={reverse} onChange={() => setReverse(!reverse)} />
              終点から起点へ
            </label>
            <label title="機関車が最後部で押す。全区間 15 km/h 以下">
              <input
                type="checkbox"
                aria-label="推進運転"
                checked={propelling}
                onChange={() => setPropelling(!propelling)}
              />
              推進運転
            </label>
            <label>
              停車
              <input
                aria-label="停車"
                placeholder="2000:60, 4500"
                aria-invalid={parsed === null}
                value={stops}
                onChange={(e) => setStops(e.target.value)}
              />
            </label>
            {tracks.length > 0 ? (
              <label>
                経由
                <select
                  aria-label="経由する番線"
                  value={viaId}
                  onChange={(e) => setVia(e.target.value)}
                >
                  <option value="">（路線どおり）</option>
                  {tracks.map((t) => (
                    <option key={t.id} value={t.id}>
                      {t.label}
                    </option>
                  ))}
                </select>
              </label>
            ) : null}
            {platforms.length > 0 ? (
              <>
                <label>
                  ホーム
                  <select
                    aria-label="停車するホーム"
                    value={platformId}
                    onChange={(e) => setPlatform(e.target.value)}
                  >
                    <option value="">（ホームに停車しない）</option>
                    {platforms.map((x) => (
                      <option key={x.id} value={x.id}>
                        {x.label}
                      </option>
                    ))}
                  </select>
                </label>
                {pf ? (
                  <label>
                    停車時間
                    <input
                      aria-label="ホームの停車時間"
                      inputMode="decimal"
                      value={dwell}
                      aria-invalid={!dwellOk}
                      onChange={(e) => setDwell(e.target.value)}
                    />
                    <span className="kr-small">秒</span>
                  </label>
                ) : null}
              </>
            ) : null}
          </div>
          <p className="kr-small">
            停車は「距離 m:停車 秒」をカンマで区切って入れます（秒を省くと 30
            秒）。距離は走り始める端から測ります。ホームに停車すると、編成長＋5 m
            が有効長に収まるかを調べます（経由を選ばないときは、そのホームの番線を経由します）。
          </p>
          <button
            type="button"
            disabled={p.busy || parsed === null || !cid || !lid || (pf !== undefined && !dwellOk)}
            onClick={() => {
              const viaIds = viaId ? [Number(viaId)] : pf ? [pf.segment] : [];
              p.onRun({
                consist_id: Number(cid),
                line_id: Number(lid),
                reverse,
                stops: [...(parsed ?? []), ...(pf ? [{ platform: pf.id, dwell_s: dwellN }] : [])],
                via: viaIds,
                propelling,
              });
            }}
          >
            計算する
          </button>
        </>
      )}
      {p.error ? <p className="kr-warn">{p.error}</p> : null}
      {r ? (
        <div aria-label="走行計算の結果">
          <p>
            <strong>
              {r.consist_name}／{r.line_name}
            </strong>
            {r.propelling ? <span className="kr-small">（推進運転：15 km/h 以下）</span> : null}
          </p>
          <dl className="kv">
            <dt>所要時分</dt>
            <dd data-testid="run-total">{fmtDuration(total)}</dd>
            <dt>距離</dt>
            <dd>{fmt1(r.result.length_m / 1000)} km</dd>
            <dt>平均速度</dt>
            <dd>{avg !== null ? `${fmt1(avg)} km/h` : "—"}</dd>
            <dt>最急勾配</dt>
            <dd>
              {fmt1(r.result.max_grade_permil)}‰（列車長 {fmt1(r.result.train_length_m)} m で平均）
            </dd>
          </dl>
          {r.result.sections.length > 1 ? (
            <table className="kr-table" aria-label="駅間の時分">
              <thead>
                <tr>
                  <th>区間 m</th>
                  <th>時分</th>
                  <th>最高</th>
                </tr>
              </thead>
              <tbody>
                {r.result.sections.map((s, i) => (
                  <tr key={i}>
                    <td>
                      {fmt1(s.from_m)}〜{fmt1(s.to_m)}
                    </td>
                    <td>{fmtDuration(s.run_ms)}</td>
                    <td>{fmt1(s.max_kmh)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : null}
          {r.restrictions && r.restrictions.length > 0 ? (
            <p className="kr-warn" data-testid="run-restrictions">
              車両が入れない線路 {r.restrictions.length}{" "}
              本（建築限界・軸重など）。線路の属性か、車両の外形・軸数を見直してください
            </p>
          ) : null}
          {r.warnings.length > 0 ? (
            <ul className="kr-issues">
              {r.warnings.map((w, i) => (
                <li key={i} className="ng">
                  {w}
                </li>
              ))}
            </ul>
          ) : (
            <p className="kr-small ok">警告はありません</p>
          )}
        </div>
      ) : null}
    </section>
  );
}

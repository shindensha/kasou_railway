// 自動ルート候補の比較表（右パネル、T-113）。行を選ぶと地図で強調し、「使う」で下書きの IP を置き換える。
// trace: T-113
import type { CandidatesView } from "../ipc";
import { CANDIDATE_COLORS } from "./draft";

export interface CandidatesPanelProps {
  view: CandidatesView | null;
  busy: boolean;
  error: string | null;
  selected: string | null;
  onSelect: (key: string) => void;
  onUse: (key: string) => void;
  onClose: () => void;
}

const km = (m: number) => (m / 1000).toFixed(2);
const minutes = (s: number) => `${Math.floor(s / 60)}分${String(Math.round(s % 60)).padStart(2, "0")}秒`;

export function CandidatesPanel(p: CandidatesPanelProps) {
  if (!p.view && !p.busy && !p.error) return null;
  const showCost = p.view?.candidates.some((c) => c.stats.cost !== null) ?? false;
  return (
    <section className="kr-track" aria-label="ルート候補">
      <h2>ルート候補</h2>
      {p.busy ? <p className="kr-muted kr-small">標高を取得して探索しています…（初回は数秒〜十数秒）</p> : null}
      {p.error ? (
        <p className="ng kr-small" role="status">
          {p.error}
        </p>
      ) : null}
      {p.view ? (
        <>
          <div className="kr-cand-scroll">
            <table className="kr-ip-table" data-testid="candidates">
              <thead>
                <tr>
                  <th>案</th>
                  <th title="延長 [km]">延長</th>
                  <th title="最大勾配 [‰]／平均勾配 [‰]">勾配</th>
                  <th title="最小曲線半径 [m]">最小R</th>
                  <th title="トンネル [km]">隧道</th>
                  <th title="橋梁・高架橋 [km]">橋高架</th>
                  <th title="土工量 [千m³]">土工</th>
                  {showCost ? <th title="建設費（評価指標）">費用</th> : null}
                  <th title="制限速度いっぱいで走った時分（加減速なし）">時分</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {p.view.candidates.map((c) => (
                  <tr
                    key={c.key}
                    data-testid={`cand-${c.key}`}
                    className={c.key === p.selected ? "kr-cand-sel" : undefined}
                    onClick={() => p.onSelect(c.key)}
                  >
                    <td>
                      <span className="kr-swatch" style={{ background: CANDIDATE_COLORS[c.key] ?? "#555" }} />
                      {c.name}
                    </td>
                    <td>{km(c.stats.length_m)}</td>
                    <td>
                      {c.stats.max_grade_permil.toFixed(1)}／{c.stats.mean_grade_permil.toFixed(1)}
                    </td>
                    <td>{c.stats.min_radius_m === null ? "—" : c.stats.min_radius_m.toFixed(0)}</td>
                    <td>{km(c.stats.tunnel_m)}</td>
                    <td>{km(c.stats.bridge_viaduct_m)}</td>
                    <td>{(c.stats.earthwork_m3 / 1000).toFixed(0)}</td>
                    {showCost ? <td>{c.stats.cost === null ? "—" : c.stats.cost.toFixed(0)}</td> : null}
                    <td>{minutes(c.stats.run_time_s)}</td>
                    <td>
                      <button
                        type="button"
                        title={c.valid ? "下書きをこの案にします" : `制約違反 ${c.errors} 件（使った後に直せます）`}
                        onClick={(e) => {
                          e.stopPropagation();
                          p.onUse(c.key);
                        }}
                      >
                        使う{c.valid ? "" : "⚠"}
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {p.view.notes.map((n, i) => (
            <p key={i} className="kr-warn kr-small">
              {n}
            </p>
          ))}
          <p className="kr-muted kr-small">格子 {p.view.cell_m}m で探索。勾配は自動縦断（切り盛り・構造物）で上限以内にしています。</p>
        </>
      ) : null}
      <div className="row">
        <button type="button" onClick={p.onClose}>
          候補を閉じる
        </button>
      </div>
    </section>
  );
}

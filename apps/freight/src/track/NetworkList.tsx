// 確定した路線の一覧（右パネル、T-116）。キロ程は線路の実長から毎回計算する。
// trace: T-116
import type { NetView } from "../ipc";

export function NetworkList({ net }: { net: NetView | null }) {
  if (!net || net.segments.length === 0) return null;
  return (
    <section className="kr-track" aria-label="確定した路線">
      <h2>確定した路線</h2>
      <table className="kr-ip-table">
        <thead>
          <tr>
            <th>路線</th>
            <th>キロ程</th>
            <th>延長 km</th>
          </tr>
        </thead>
        <tbody>
          {net.lines.map((l) => (
            <tr key={l.id} data-testid={`line-${l.id}`}>
              <td>{l.name}</td>
              <td>
                {l.km_from}〜{l.km_to}
              </td>
              <td>{(l.length_m / 1000).toFixed(3)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="kr-muted kr-small">線路 {net.segments.length} 本（並行線 {net.segments.filter((s) => s.parallel).length} 本）</p>
      {net.issues.map((m, i) => (
        <p key={i} className="kr-warn kr-small">
          {m}
        </p>
      ))}
    </section>
  );
}

// 建設費の内訳（右パネル、T-114）。建設費は評価指標で、単位は架空の「建設費単位」。
// trace: T-114
import type { ProfileView } from "../ipc";

function qty(q: number, unit: string) {
  if (unit === "km") return `${q.toFixed(2)} km`;
  if (unit === "組") return `${q} 組`;
  return `${Math.round(q).toLocaleString("ja-JP")} ${unit}`;
}

export function CostTable({ cost }: { cost: ProfileView["cost"] }) {
  if (!cost) return null;
  return (
    <section className="kr-track" aria-label="建設費">
      <h2>建設費（評価指標）</h2>
      <table className="kr-ip-table">
        <thead>
          <tr>
            <th>項目</th>
            <th>数量</th>
            <th>費用</th>
          </tr>
        </thead>
        <tbody>
          {cost.items.map((i) => (
            <tr key={i.key} data-testid={`cost-${i.key}`}>
              <td>{i.label}</td>
              <td>{qty(i.quantity, i.unit)}</td>
              <td>{i.amount.toFixed(1)}</td>
            </tr>
          ))}
          <tr>
            <td>
              <strong>計</strong>
            </td>
            <td />
            <td>
              <strong>{cost.total.toFixed(1)}</strong>
            </td>
          </tr>
        </tbody>
      </table>
      <p className="kr-muted kr-small">単価はゲーム内の架空の値です（単位：建設費単位）。駅・信号の費用は今後加えます。</p>
    </section>
  );
}

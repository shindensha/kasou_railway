// 運転曲線（簡易、下ドック）：距離-速度と制限速度。詳しいグラフ（時間-速度・比較）は T-305 で作る。
// trace: T-304
import type { RunView } from "../ipc";

const W = 900;
const H = 160;
const PAD = { l: 40, r: 8, t: 8, b: 20 };

const PHASE_COLOR: Record<string, string> = {
  Power: "#1f4e79",
  Cruise: "#3b7d3b",
  Coast: "#a07800",
  Brake: "#b03030",
};

export function RunChart({ run }: { run: RunView | null }) {
  if (!run || run.result.profile.length < 2) {
    return <p className="kr-muted">走行計算をすると、ここに運転曲線（距離-速度）を表示します。</p>;
  }
  const pts = run.result.profile;
  const len = Math.max(run.result.length_m, 1);
  const vtop = Math.max(
    20,
    Math.ceil(Math.max(...pts.map((p) => Math.max(p.v_kmh, p.vmax_kmh))) / 20) * 20,
  );
  const x = (s: number) => PAD.l + ((W - PAD.l - PAD.r) * s) / len;
  const y = (v: number) => H - PAD.b - ((H - PAD.t - PAD.b) * v) / vtop;
  // 速度は区間ごとに状態の色で描く
  const segs = pts.slice(1).map((p, i) => {
    const a = pts[i]!;
    return (
      <line
        key={i}
        x1={x(a.s_m)}
        y1={y(a.v_kmh)}
        x2={x(p.s_m)}
        y2={y(p.v_kmh)}
        stroke={PHASE_COLOR[a.phase] ?? "#1f4e79"}
        strokeWidth={2}
      />
    );
  });
  const limit = pts.map((p) => `${x(p.s_m)},${y(p.vmax_kmh)}`).join(" ");
  const ticks = [];
  for (let v = 0; v <= vtop; v += 20) ticks.push(v);
  const kmStep = len > 20000 ? 5000 : len > 5000 ? 1000 : 500;
  const kms = [];
  for (let s = 0; s <= len; s += kmStep) kms.push(s);
  return (
    <figure className="kr-runchart" aria-label="運転曲線">
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label="距離と速度のグラフ">
        {ticks.map((v) => (
          <g key={v}>
            <line x1={PAD.l} x2={W - PAD.r} y1={y(v)} y2={y(v)} stroke="#e2e6ea" />
            <text x={PAD.l - 4} y={y(v) + 4} textAnchor="end" fontSize="10">
              {v}
            </text>
          </g>
        ))}
        {kms.map((s) => (
          <text key={s} x={x(s)} y={H - 4} textAnchor="middle" fontSize="10">
            {s / 1000}km
          </text>
        ))}
        <polyline points={limit} fill="none" stroke="#999" strokeDasharray="4 3" />
        {segs}
      </svg>
      <figcaption className="kr-small">
        速度（km/h）：<span style={{ color: PHASE_COLOR.Power }}>力行</span>・
        <span style={{ color: PHASE_COLOR.Cruise }}>定速</span>・
        <span style={{ color: PHASE_COLOR.Coast }}>惰行</span>・
        <span style={{ color: PHASE_COLOR.Brake }}>制動</span>、点線は制限速度（列車長を考慮）
      </figcaption>
    </figure>
  );
}

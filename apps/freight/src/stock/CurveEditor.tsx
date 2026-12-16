// 性能曲線エディタ（T-303、VEH-006、05章 §1.3）：横軸 速度、縦軸 加速度・減速度（km/h/s）か引張力（kN）。
// 点をドラッグ、グラフをダブルクリックで点を足す、点を右クリックで消す、点を選んで矢印キーで動かす、表で数値入力。
// 検証（速度は単調増加、値は 0〜上限、速度 0 の値は 0 より大きい）はサービスと同じ規則。
// trace: T-303
import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import {
  addPoint,
  curveIssues,
  maxY,
  movePoint,
  removePoint,
  setCell,
  V_STEP,
  yStep,
  type CurveKind,
  type Pt,
} from "./curve";

const W = 420;
const H = 200;
const PAD = { l: 44, r: 12, t: 10, b: 26 };

type Props = {
  /** 見出し（例：「加速性能」） */
  label: string;
  kind: CurveKind;
  points: Pt[];
  /** 形式の最高速度（横軸の目安） */
  vmax: number;
  onChange: (pts: Pt[]) => void;
};

type Scale = { vtop: number; ytop: number };

function niceCeil(x: number): number {
  if (x <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(x));
  for (const m of [1, 2, 2.5, 5, 10]) if (x <= m * p) return m * p;
  return 10 * p;
}

function scaleOf(pts: Pt[], kind: CurveKind, vmax: number): Scale {
  const vlast = pts.length > 0 ? pts[pts.length - 1]![0] : 0;
  const ymax = Math.max(0, ...pts.map((p) => p[1]));
  return {
    vtop: niceCeil(Math.max(vmax, vlast, 10) * 1.05),
    ytop: Math.min(niceCeil(Math.max(ymax * 1.25, yStep(kind) * 10)), maxY(kind)),
  };
}

const unitOf = (kind: CurveKind) => (kind === "force" ? "kN" : "km/h/s");

export function CurveEditor({ label, kind, points, vmax, onChange }: Props) {
  const svgRef = useRef<SVGSVGElement>(null);
  const [drag, setDrag] = useState<{ i: number; s: Scale } | null>(null);
  const [sel, setSel] = useState<number | null>(null);
  const live = scaleOf(points, kind, vmax);
  // ドラッグ中は目盛りを固定する（点を上へ動かしても軸が逃げないように）
  const s = drag?.s ?? live;
  const x = (v: number) => PAD.l + ((W - PAD.l - PAD.r) * v) / s.vtop;
  const y = (q: number) => H - PAD.b - ((H - PAD.t - PAD.b) * q) / s.ytop;
  const toData = (e: { clientX: number; clientY: number }): [number, number] => {
    const svg = svgRef.current;
    let px = e.clientX;
    let py = e.clientY;
    const ctm = svg?.getScreenCTM?.();
    if (svg && ctm && typeof svg.createSVGPoint === "function") {
      const p = svg.createSVGPoint();
      p.x = e.clientX;
      p.y = e.clientY;
      const q = p.matrixTransform(ctm.inverse());
      px = q.x;
      py = q.y;
    }
    return [
      ((px - PAD.l) * s.vtop) / (W - PAD.l - PAD.r),
      ((H - PAD.b - py) * s.ytop) / (H - PAD.t - PAD.b),
    ];
  };
  const issues = curveIssues(points, kind);
  const unit = unitOf(kind);
  const onMove = (e: PointerEvent<SVGSVGElement>) => {
    if (!drag) return;
    const [v, q] = toData(e);
    const next = movePoint(points, drag.i, v, q, kind, s.vtop);
    if (next[drag.i]![0] !== points[drag.i]![0] || next[drag.i]![1] !== points[drag.i]![1])
      onChange(next);
  };
  const onKey = (i: number) => (e: KeyboardEvent<SVGCircleElement>) => {
    const p = points[i];
    if (!p) return;
    const dy = yStep(kind) * (e.shiftKey ? 10 : 1);
    const dv = V_STEP * (e.shiftKey ? 10 : 1);
    const moves: Record<string, [number, number]> = {
      ArrowUp: [p[0], p[1] + dy],
      ArrowDown: [p[0], p[1] - dy],
      ArrowRight: [p[0] + dv, p[1]],
      ArrowLeft: [p[0] - dv, p[1]],
    };
    const m = moves[e.key];
    if (m) {
      e.preventDefault();
      onChange(movePoint(points, i, m[0], m[1], kind, s.vtop));
    } else if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      onChange(removePoint(points, i));
      setSel(null);
    }
  };
  const vticks: number[] = [];
  const vstep = niceCeil(s.vtop / 6);
  for (let v = 0; v <= s.vtop + 1e-9; v += vstep) vticks.push(v);
  const yticks: number[] = [];
  const ystep = niceCeil(s.ytop / 4);
  for (let q = 0; q <= s.ytop + 1e-9; q += ystep) yticks.push(Math.round(q * 1000) / 1000);
  const line = points.map(([v, q]) => `${x(v)},${y(q)}`).join(" ");
  // 最後の点から横軸の端までは一定（サービスの補間と同じ）
  const last = points[points.length - 1];
  const tail = last ? `${x(last[0])},${y(last[1])} ${x(s.vtop)},${y(last[1])}` : "";
  return (
    <div className="kr-curve" aria-label={`${label}の曲線エディタ`}>
      <div className="kr-small">
        {label}（横：速度 km/h、縦：{unit}）
      </div>
      <svg
        ref={svgRef}
        viewBox={`0 0 ${W} ${H}`}
        role="img"
        aria-label={`${label}のグラフ`}
        data-testid={`curve-${kind}`}
        onPointerMove={onMove}
        onPointerUp={() => setDrag(null)}
        onPointerLeave={() => setDrag(null)}
        onDoubleClick={(e) => {
          const [v] = toData(e);
          onChange(addPoint(points, v, kind, s.vtop));
        }}
        style={{ touchAction: "none", userSelect: "none" }}
      >
        <rect
          x={PAD.l}
          y={PAD.t}
          width={W - PAD.l - PAD.r}
          height={H - PAD.t - PAD.b}
          fill="#fbfcfd"
        />
        {yticks.map((q) => (
          <g key={`y${q}`}>
            <line x1={PAD.l} x2={W - PAD.r} y1={y(q)} y2={y(q)} stroke="#e2e6ea" />
            <text x={PAD.l - 4} y={y(q) + 4} textAnchor="end" fontSize="10">
              {q}
            </text>
          </g>
        ))}
        {vticks.map((v) => (
          <text key={`v${v}`} x={x(v)} y={H - 8} textAnchor="middle" fontSize="10">
            {v}
          </text>
        ))}
        {vmax > 0 ? (
          <line
            x1={x(vmax)}
            x2={x(vmax)}
            y1={PAD.t}
            y2={H - PAD.b}
            stroke="#bbb"
            strokeDasharray="3 3"
          >
            <title>最高速度 {vmax} km/h</title>
          </line>
        ) : null}
        <polyline
          points={tail}
          fill="none"
          stroke="#1f4e79"
          strokeWidth={1.5}
          strokeDasharray="4 3"
        />
        <polyline points={line} fill="none" stroke="#1f4e79" strokeWidth={2} />
        {points.map(([v, q], i) => (
          <circle
            key={i}
            data-testid={`curve-${kind}-pt-${i}`}
            cx={x(v)}
            cy={y(q)}
            r={sel === i || drag?.i === i ? 7 : 5}
            fill={sel === i ? "#e67e22" : "#1f4e79"}
            stroke="#fff"
            strokeWidth={1.5}
            tabIndex={0}
            role="button"
            aria-label={`${i + 1} 番目の点（${v} km/h、${q} ${unit}）`}
            style={{ cursor: "grab" }}
            onPointerDown={(e) => {
              // 文字の選択を始めない（ドラッグがグラフの外へ出ても）
              e.preventDefault();
              e.stopPropagation();
              setSel(i);
              setDrag({ i, s: live });
              (e.currentTarget.ownerSVGElement as SVGSVGElement | null)?.setPointerCapture?.(
                e.pointerId,
              );
            }}
            onFocus={() => setSel(i)}
            onKeyDown={onKey(i)}
            onDoubleClick={(e) => e.stopPropagation()}
            onContextMenu={(e) => {
              e.preventDefault();
              onChange(removePoint(points, i));
              setSel(null);
            }}
          >
            <title>
              {v} km/h、{q} {unit}
            </title>
          </circle>
        ))}
      </svg>
      <table className="kr-table kr-curve-table" aria-label={`${label}の点`}>
        <thead>
          <tr>
            <th>#</th>
            <th>速度 km/h</th>
            <th>{unit}</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {points.map(([v, q], i) => (
            <tr key={i} className={sel === i ? "is-selected" : ""}>
              <td>{i + 1}</td>
              {([0, 1] as const).map((col) => {
                const val = col === 0 ? v : q;
                return (
                  <td key={col}>
                    <input
                      key={`${i}-${col}-${val}`}
                      aria-label={`${label} ${i + 1} 番目の${col === 0 ? "速度" : "値"}`}
                      inputMode="decimal"
                      defaultValue={String(val)}
                      onBlur={(e) => {
                        const n = Number(e.target.value);
                        if (e.target.value.trim() !== "" && n !== val)
                          onChange(setCell(points, i, col, n));
                      }}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                      }}
                    />
                  </td>
                );
              })}
              <td>
                <button
                  type="button"
                  disabled={points.length <= 1}
                  aria-label={`${label} ${i + 1} 番目の点を消す`}
                  onClick={() => onChange(removePoint(points, i))}
                >
                  消す
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="kr-row">
        <button
          type="button"
          onClick={() => {
            const lastV = last ? last[0] : 0;
            const v = Math.min(
              lastV + Math.max(10, Math.round(vmax / 10)),
              Math.max(vmax, lastV + V_STEP),
            );
            onChange(
              addPoint(
                points,
                v > lastV ? v : lastV + V_STEP,
                kind,
                Math.max(vmax, lastV + V_STEP),
              ),
            );
          }}
        >
          点を足す
        </button>
      </div>
      {issues.length > 0 ? (
        <ul className="kr-warn kr-small" aria-label={`${label}の誤り`}>
          {issues.map((m) => (
            <li key={m}>{m}</li>
          ))}
        </ul>
      ) : (
        <p className="kr-small">
          グラフの点をドラッグ、ダブルクリックで点を足す、右クリックで点を消す。
        </p>
      )}
    </div>
  );
}

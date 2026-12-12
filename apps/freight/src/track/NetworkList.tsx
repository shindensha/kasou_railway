// 確定した路線の一覧と編集（右パネル、T-116）、線路網全体の建設費（T-114）、線路の設定（T-109・T-114）。
// キロ程は線路の実長から毎回計算する。
// trace: T-109, T-114, T-116
import { useEffect, useState } from "react";
import type { LineInput, NetCost, NetView, TrackSettings } from "../ipc";

type Line = NetView["lines"][number];

function LineEditor({
  line,
  busy,
  onSave,
  onCancel,
}: {
  line: Line;
  busy: boolean;
  onSave: (l: LineInput) => void;
  onCancel: () => void;
}) {
  const [name, setName] = useState(line.name);
  const [color, setColor] = useState(line.color ?? "#1f4e79");
  const [useColor, setUseColor] = useState(line.color !== null);
  const [km0, setKm0] = useState(String(line.start_km_m));
  const [breaks, setBreaks] = useState(
    line.breaks.map((b) => ({ d: String(b.distance_m), km: String(b.km_m) })),
  );
  const [err, setErr] = useState<string | null>(null);
  const save = () => {
    const start = Number(km0);
    const bs = breaks.map((b) => ({
      distance_m: Number(b.d),
      km_m: Number(b.km),
    }));
    if (!name.trim()) return setErr("路線名を入れてください");
    if (!Number.isFinite(start)) return setErr("起点キロ程は数で入れてください（m）");
    if (
      bs.some(
        (b) =>
          !Number.isFinite(b.distance_m) ||
          !Number.isFinite(b.km_m) ||
          b.distance_m < 0 ||
          b.distance_m > line.length_m,
      )
    )
      return setErr(`キロ程の飛びの位置は 0〜${line.length_m.toFixed(0)}m の数で入れてください`);
    setErr(null);
    onSave({
      id: line.id,
      name: name.trim(),
      color: useColor ? color : null,
      start_km_m: start,
      breaks: bs,
    });
  };
  return (
    <div className="kr-form" data-testid={`line-editor-${line.id}`}>
      <label>
        路線名
        <input aria-label="路線名" value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <label>
        <input type="checkbox" checked={useColor} onChange={(e) => setUseColor(e.target.checked)} />{" "}
        色
        <input
          type="color"
          aria-label="路線の色"
          value={color}
          disabled={!useColor}
          onChange={(e) => setColor(e.target.value)}
        />
      </label>
      <label>
        起点キロ程
        <input
          aria-label="起点キロ程"
          className="kr-radius"
          value={km0}
          onChange={(e) => setKm0(e.target.value)}
        />
        m
      </label>
      <div>
        キロ程の飛び
        {breaks.map((b, i) => (
          <div className="row" key={i}>
            起点から
            <input
              aria-label="飛びの位置"
              className="kr-radius"
              value={b.d}
              onChange={(e) =>
                setBreaks(breaks.map((x, k) => (k === i ? { ...x, d: e.target.value } : x)))
              }
            />
            m を
            <input
              aria-label="飛びの後のキロ程"
              className="kr-radius"
              value={b.km}
              onChange={(e) =>
                setBreaks(breaks.map((x, k) => (k === i ? { ...x, km: e.target.value } : x)))
              }
            />
            m に
            <button
              type="button"
              aria-label="この飛びを消す"
              onClick={() => setBreaks(breaks.filter((_, k) => k !== i))}
            >
              ×
            </button>
          </div>
        ))}
        <button
          type="button"
          onClick={() =>
            setBreaks([...breaks, { d: String(Math.round(line.length_m / 2)), km: "0" }])
          }
        >
          飛びを足す
        </button>
      </div>
      {err ? <p className="ng kr-small">{err}</p> : null}
      <div className="row">
        <button type="button" className="primary" disabled={busy} onClick={save}>
          保存
        </button>
        <button type="button" onClick={onCancel}>
          やめる
        </button>
      </div>
    </div>
  );
}

const COST_LABELS: [string, string][] = [
  ["at_grade_per_km", "地平 /km"],
  ["embankment_per_km", "盛土 /km"],
  ["cut_per_km", "切土 /km"],
  ["viaduct_per_km", "高架橋 /km"],
  ["tunnel_per_km", "トンネル /km"],
  ["bridge_per_km", "橋梁 /km"],
  ["slope_per_km", "取付け /km"],
  ["double_factor", "複線係数"],
  ["quadruple_factor", "複々線係数"],
  ["earthwork_per_m3", "土工 /m³"],
  ["land_per_m2", "用地 /m²"],
  ["switch_each", "分岐器 /組"],
  ["electrification_per_km", "電化 /km"],
  ["formation_width_m", "施工基面幅 m"],
  ["side_slope", "のり勾配 1:n"],
  ["land_margin_m", "用地の余裕 m"],
];

function SettingsEditor({
  settings,
  busy,
  onSave,
}: {
  settings: TrackSettings;
  busy: boolean;
  onSave: (t: TrackSettings) => void;
}) {
  const [c, setC] = useState(() =>
    Object.fromEntries(Object.entries(settings.clearance).map(([k, v]) => [k, String(v)])),
  );
  const [u, setU] = useState(() =>
    Object.fromEntries(Object.entries(settings.unit_costs).map(([k, v]) => [k, String(v)])),
  );
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    setC(Object.fromEntries(Object.entries(settings.clearance).map(([k, v]) => [k, String(v)])));
    setU(Object.fromEntries(Object.entries(settings.unit_costs).map(([k, v]) => [k, String(v)])));
    setErr(null);
  }, [settings]);
  const save = () => {
    const num = (o: Record<string, string>) =>
      Object.fromEntries(Object.entries(o).map(([k, v]) => [k, Number(v)]));
    const cc = num(c);
    const uu = num(u);
    if ([...Object.values(cc), ...Object.values(uu)].some((x) => !Number.isFinite(x) || x < 0))
      return setErr("0 以上の数を入れてください");
    setErr(null);
    onSave({ clearance: cc as TrackSettings["clearance"], unit_costs: uu });
  };
  const field = (
    o: Record<string, string>,
    set: (x: Record<string, string>) => void,
    k: string,
    l: string,
  ) => (
    <label key={k}>
      {l}
      <input
        aria-label={l}
        className="kr-radius"
        value={o[k] ?? ""}
        onChange={(e) => set({ ...o, [k]: e.target.value })}
      />
    </label>
  );
  return (
    <div className="kr-form" data-testid="track-settings">
      <strong className="kr-small">立体交差の必要離隔 [m]</strong>
      {field(c, setC, "structure_m", "上の構造の厚さ")}
      {field(c, setC, "gauge_electrified_m", "建築限界（電化）")}
      {field(c, setC, "gauge_non_electrified_m", "建築限界（非電化）")}
      <strong className="kr-small">建設費の単価（建設費単位）</strong>
      {COST_LABELS.map(([k, l]) => field(u, setU, k, l))}
      {err ? <p className="ng kr-small">{err}</p> : null}
      <button type="button" className="primary" disabled={busy} onClick={save}>
        設定を保存
      </button>
    </div>
  );
}

export interface NetworkListProps {
  net: NetView | null;
  busy: boolean;
  hasProject: boolean;
  costMode: boolean;
  onSaveLine: (l: LineInput) => void;
  /** 線路網全体の建設費 */
  cost: NetCost | null;
  costBusy: boolean;
  onCost: () => void;
  settings: TrackSettings | null;
  onSaveSettings: (t: TrackSettings) => void;
}

export function NetworkList(p: NetworkListProps) {
  const [editing, setEditing] = useState<number | null>(null);
  useEffect(() => {
    if (editing !== null && !p.net?.lines.some((l) => l.id === editing)) setEditing(null);
  }, [p.net, editing]);
  const net = p.net;
  return (
    <>
      {net && net.segments.length > 0 ? (
        <section className="kr-track" aria-label="確定した路線">
          <h2>確定した路線</h2>
          <table className="kr-ip-table">
            <thead>
              <tr>
                <th>路線</th>
                <th>キロ程</th>
                <th>延長 km</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {net.lines.map((l) => (
                <tr key={l.id} data-testid={`line-${l.id}`}>
                  <td>
                    {l.color ? (
                      <span className="kr-swatch" style={{ background: l.color }} />
                    ) : null}
                    {l.name}
                  </td>
                  <td>
                    {l.km_from}〜{l.km_to}
                  </td>
                  <td>{(l.length_m / 1000).toFixed(3)}</td>
                  <td>
                    <button
                      type="button"
                      aria-label={`${l.name} を編集`}
                      disabled={!p.hasProject}
                      onClick={() => setEditing(l.id)}
                    >
                      編集
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {editing !== null
            ? net.lines
                .filter((l) => l.id === editing)
                .map((l) => (
                  <LineEditor
                    key={l.id}
                    line={l}
                    busy={p.busy}
                    onCancel={() => setEditing(null)}
                    onSave={(x) => {
                      p.onSaveLine(x);
                      setEditing(null);
                    }}
                  />
                ))
            : null}
          <p className="kr-muted kr-small">
            線路 {net.segments.length} 本（並行線 {net.segments.filter((s) => s.parallel).length}{" "}
            本）、分岐器 {net.nodes.filter((n) => n.kind === "switch").length}・平面交差{" "}
            {net.nodes.filter((n) => n.kind === "crossing").length}
          </p>
          {net.issues.map((m, i) => (
            <p key={i} className="kr-warn kr-small">
              {m}
            </p>
          ))}
          {p.costMode ? (
            <div className="row">
              <button type="button" disabled={p.costBusy || !p.hasProject} onClick={p.onCost}>
                {p.costBusy ? "計算中…" : "線路網の建設費を計算"}
              </button>
              {p.cost ? (
                <span data-testid="network-cost">
                  合計 {p.cost.total.toFixed(1)}（分岐器 {p.cost.switches} 組を含む）
                </span>
              ) : null}
            </div>
          ) : null}
          {p.cost?.notes.map((n, i) => (
            <p key={i} className="kr-warn kr-small">
              {n}
            </p>
          ))}
        </section>
      ) : null}
      {p.hasProject && p.settings ? (
        <section className="kr-track" aria-label="線路の設定">
          <details>
            <summary>線路の設定（立体交差の離隔・建設費の単価）</summary>
            <SettingsEditor settings={p.settings} busy={p.busy} onSave={p.onSaveSettings} />
          </details>
        </section>
      ) : null}
    </>
  );
}

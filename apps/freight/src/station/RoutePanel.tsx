// 進路・競合表・連動（T-209・T-210）：駅の進路表（下）、選んだ進路の詳細と競合（右）、
// 連動で設定してみる・自己点検（右）。配線図には選んだ進路と、競合する進路を重ねて描く（STN-011）。
// trace: T-209, T-210
import type { RouteView, SelfCheck, SpanView, TryResult } from "../ipc";

/** 配線図に重ねる進路の線 */
export interface RouteMarks {
  path: SpanView[];
  overlap: SpanView[];
  conflicts: SpanView[];
}

/** 選んだ進路と、競合する進路の線 */
export function routeMarks(routes: RouteView[], selected: number | null): RouteMarks | null {
  const r = routes.find((x) => x.index === selected);
  if (!r) return null;
  const byIndex = new Map(routes.map((x) => [x.index, x]));
  return {
    path: r.path,
    overlap: r.overlap,
    conflicts: r.conflicts.flatMap((c) => byIndex.get(c.route)?.path ?? []),
  };
}

const posLabel = (p: string) => (p === "reverse" ? "反位" : "定位");

type TableProps = {
  routes: RouteView[];
  selected: number | null;
  trying: number[];
  onSelect: (index: number) => void;
  onToggleTry: (index: number) => void;
};

/** 進路表（この駅を通る進路） */
export function RouteTable({ routes, selected, trying, onSelect, onToggleTry }: TableProps) {
  if (routes.length === 0) {
    return (
      <p className="kr-muted">
        この駅を通る進路はありません。信号を置くと、信号機から進路を作ります。
      </p>
    );
  }
  return (
    <table className="kr-table" aria-label="進路表">
      <thead>
        <tr>
          <th>試す</th>
          <th>進路</th>
          <th>種別</th>
          <th>制限</th>
          <th>長さ</th>
          <th>分岐器</th>
          <th>競合</th>
        </tr>
      </thead>
      <tbody>
        {routes.map((r) => (
          <tr
            key={r.index}
            data-testid={`route-${r.index}`}
            className={selected === r.index ? "is-selected" : ""}
            onClick={() => onSelect(r.index)}
          >
            <td onClick={(e) => e.stopPropagation()}>
              <input
                type="checkbox"
                aria-label={`${r.name} を試す`}
                checked={trying.includes(r.index)}
                onChange={() => onToggleTry(r.index)}
              />
            </td>
            <td>{r.name}</td>
            <td>{r.kind === "shunt" ? "入換" : "列車"}</td>
            <td>{Math.round(r.speed_kmh)} km/h</td>
            <td>{Math.round(r.length_m)} m</td>
            <td>{r.points.map((p) => `${p.node}${posLabel(p.pos)}`).join("・") || "なし"}</td>
            <td>{r.conflicts.length}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

type InspectorProps = {
  route: RouteView;
  all: RouteView[];
  onSelect: (index: number) => void;
};

/** 選んだ進路の詳細と競合 */
export function RouteInspector({ route, all, onSelect }: InspectorProps) {
  const byIndex = new Map(all.map((x) => [x.index, x]));
  return (
    <section className="kr-track" aria-label="進路">
      <h2>進路：{route.name}</h2>
      <p className="kr-small">
        {route.kind === "shunt" ? "入換進路" : "列車進路"}・{Math.round(route.length_m)} m・制限{" "}
        {Math.round(route.speed_kmh)} km/h{route.diverging ? "（分岐器の反位を通る）" : ""}
      </p>
      <dl className="kr-dl">
        <dt>分岐器</dt>
        <dd>{route.points.map((p) => `${p.node} ${posLabel(p.pos)}`).join("、") || "なし"}</dd>
        <dt>側面防護</dt>
        <dd>{route.flank.map((p) => `${p.node} ${posLabel(p.pos)}`).join("、") || "なし"}</dd>
        <dt>軌道回路</dt>
        <dd>{route.tvds.join(" → ")}</dd>
        <dt>駅間の閉塞</dt>
        <dd>{route.block ?? "なし（駅の中）"}</dd>
        <dt>過走余裕</dt>
        <dd>
          {route.exit === null
            ? "なし（車止めまで）"
            : route.kind === "shunt"
              ? "なし（入換）"
              : `${route.overlap_tvds.join("・") || "番線の中"}${route.short_overlap ? "（短い：警戒）" : ""}`}
        </dd>
      </dl>
      <h3>競合する進路（{route.conflicts.length}）</h3>
      {route.conflicts.length === 0 ? (
        <p className="kr-small">なし</p>
      ) : (
        <ul className="kr-issues kr-issue-links" aria-label="競合する進路">
          {route.conflicts.map((c) => (
            <li key={c.route}>
              <button type="button" className="kr-link" onClick={() => onSelect(c.route)}>
                {byIndex.get(c.route)?.name ?? c.route}（{c.reasons.join("・")}）
              </button>
            </li>
          ))}
        </ul>
      )}
      <p className="kr-small">配線図：太線が進路、破線が過走余裕、赤が競合する進路です。</p>
    </section>
  );
}

type TryProps = {
  all: RouteView[];
  trying: number[];
  results: TryResult[] | null;
  selfCheck: SelfCheck | null;
  busy: boolean;
  onTry: () => void;
  onClear: () => void;
  onSelfCheck: () => void;
};

/** 連動で設定してみる・自己点検 */
export function RouteTryPanel({
  all,
  trying,
  results,
  selfCheck,
  busy,
  onTry,
  onClear,
  onSelfCheck,
}: TryProps) {
  const name = (i: number) => all.find((r) => r.index === i)?.name ?? String(i);
  return (
    <section className="kr-track" aria-label="連動を試す">
      <h2>連動を試す</h2>
      <p className="kr-small">
        進路表の「試す」に印を付けた進路を、その順に連動で設定してみます（分岐器の転換を待ってから結果を出します）。
      </p>
      {trying.length > 0 ? (
        <ol className="kr-small" aria-label="試す進路">
          {trying.map((i) => (
            <li key={i}>{name(i)}</li>
          ))}
        </ol>
      ) : null}
      <div className="kr-row">
        <button type="button" disabled={busy || trying.length === 0} onClick={onTry}>
          連動で設定してみる
        </button>
        <button type="button" disabled={busy || trying.length === 0} onClick={onClear}>
          印を消す
        </button>
      </div>
      {results ? (
        <ul className="kr-issues kr-issue-links" aria-label="設定の結果">
          {results.map((r, idx) => (
            <li key={`${r.route}-${idx}`} className={r.ok ? "" : "kr-warn"}>
              {name(r.route)}：
              {r.ok
                ? `${r.state}${r.proceed ? "（信号は進行）" : "（信号は停止）"}`
                : `断られた：${r.message}`}
            </li>
          ))}
        </ul>
      ) : null}
      <div className="kr-row">
        <button type="button" disabled={busy || all.length === 0} onClick={onSelfCheck}>
          連動を自己点検（1万手）
        </button>
      </div>
      {selfCheck ? (
        <p className="kr-small" data-testid="self-check">
          自己点検：違反なし（進路 {selfCheck.routes}・{selfCheck.steps} 手・列車が進路に入った回数{" "}
          {selfCheck.entries}・設定 {selfCheck.requests_ok}／断り {selfCheck.requests_refused}）
        </p>
      ) : null}
    </section>
  );
}

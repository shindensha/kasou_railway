// 軌道回路・信号機（T-207・T-208）：自動配置・軌道回路の色分け・継目の追加・検査の結果（右パネル）と、
// 選んだ信号機・継目の属性。
// trace: T-207, T-208
import { useEffect, useState } from "react";
import type {
  AspectSet,
  JointView,
  SignalKindCode,
  SignalView,
  SignallingView,
  UpdateSignalInput,
} from "../ipc";
import type { SignalsGeoJson } from "../map/MapView";

export const SIGNAL_KINDS: [SignalKindCode, string][] = [
  ["home", "場内"],
  ["starting", "出発"],
  ["block", "閉塞"],
  ["distant", "遠方"],
  ["repeater", "中継"],
  ["shunt", "入換"],
];

export const ASPECT_SETS: [AspectSet, string][] = [
  ["3", "3現示"],
  ["4", "4現示"],
  ["5", "5現示（既定）"],
  ["6", "6現示"],
];

/** 信号機の種別ごとの色（配線図・地図で同じ） */
export const SIGNAL_COLOR: Record<string, string> = {
  home: "#c0392b",
  starting: "#27ae60",
  block: "#2471a3",
  shunt: "#7f8c8d",
  distant: "#8e44ad",
  repeater: "#8e44ad",
};

/** 地図に描く信号機・継目 */
export function signalsGeoJson(v: SignallingView | null, selected: number | null): SignalsGeoJson {
  if (!v) return { type: "FeatureCollection", features: [] };
  return {
    type: "FeatureCollection",
    features: [
      ...v.joints.map((j) => ({
        type: "Feature" as const,
        properties: { id: j.id, kind: "joint", selected: false, name: "" },
        geometry: { type: "Point" as const, coordinates: [j.lon, j.lat] as [number, number] },
      })),
      ...v.signals.map((s) => ({
        type: "Feature" as const,
        properties: { id: s.id, kind: s.kind, selected: s.id === selected, name: s.name },
        geometry: { type: "Point" as const, coordinates: [s.lon, s.lat] as [number, number] },
      })),
    ],
  };
}

/** 信号機の数を種別ごとに「場内 4・出発 8」の形で */
export function signalSummary(v: SignallingView): string {
  const parts = SIGNAL_KINDS.map(
    ([k, l]) => [l, v.signals.filter((s) => s.kind === k).length] as const,
  )
    .filter(([, n]) => n > 0)
    .map(([l, n]) => `${l} ${n}`);
  return parts.length > 0 ? parts.join("・") : "なし";
}

type PanelProps = {
  view: SignallingView | null;
  busy: boolean;
  showTvd: boolean;
  onShowTvd: (v: boolean) => void;
  addingJoint: boolean;
  onAddingJoint: (v: boolean) => void;
  onGenerate: (aspects: AspectSet) => void;
  onClear: () => void;
  /** 検査の結果を押したとき（関係する信号機・継目を選ぶ） */
  onPickIssue: (signal: number | null, joint: number | null) => void;
};

/** 右パネル：信号・軌道回路 */
export function SignallingPanel({
  view,
  busy,
  showTvd,
  onShowTvd,
  addingJoint,
  onAddingJoint,
  onGenerate,
  onClear,
  onPickIssue,
}: PanelProps) {
  const [aspects, setAspects] = useState<AspectSet>("5");
  const errors = view?.issues.filter((i) => i.error) ?? [];
  const warns = view?.issues.filter((i) => !i.error) ?? [];
  return (
    <section className="kr-track" aria-label="信号・軌道回路">
      <h2>信号・軌道回路</h2>
      {view ? (
        <p className="kr-small" data-testid="signal-summary">
          信号機 {view.signals.length}（{signalSummary(view)}）・軌道回路 {view.tvds.length}・継目{" "}
          {view.joints.length}
          {view.removed > 0 ? `・手動で消した所 ${view.removed}` : ""}
        </p>
      ) : null}
      <div className="kr-form">
        <label>
          現示体系
          <select
            aria-label="現示体系"
            value={aspects}
            onChange={(e) => setAspects(e.target.value as AspectSet)}
          >
            {ASPECT_SETS.map(([c, l]) => (
              <option key={c} value={c}>
                {l}
              </option>
            ))}
          </select>
        </label>
      </div>
      <div className="kr-row">
        <button type="button" disabled={busy} onClick={() => onGenerate(aspects)}>
          信号を自動で置く
        </button>
        <button
          type="button"
          disabled={
            busy ||
            !view ||
            (view.signals.length === 0 && view.joints.length === 0 && view.removed === 0)
          }
          onClick={onClear}
        >
          すべて消す
        </button>
      </div>
      <p className="kr-small">
        線路網全体に、継目（分岐器の警標の外）と、出発・場内・閉塞信号を置きます。手動で置いた・動かした・消したものはそのまま残ります。
      </p>
      <div className="kr-row">
        <label>
          <input
            type="checkbox"
            aria-label="軌道回路を色分け"
            checked={showTvd}
            onChange={(e) => onShowTvd(e.target.checked)}
          />
          軌道回路を色分け
        </label>
        <label>
          <input
            type="checkbox"
            aria-label="継目を足す"
            checked={addingJoint}
            onChange={(e) => onAddingJoint(e.target.checked)}
          />
          継目を足す（配線図の線路をクリック）
        </label>
      </div>
      {view && view.issues.length > 0 ? (
        <div aria-label="信号の検査">
          <p className={errors.length > 0 ? "kr-warn kr-small" : "kr-small"}>
            検査：エラー {errors.length}・注意 {warns.length}
          </p>
          <ul className="kr-issues kr-issue-links">
            {[...errors, ...warns].map((i, k) => (
              <li key={k} className={i.error ? "ng" : "kr-warn"}>
                <button
                  type="button"
                  className="kr-link"
                  onClick={() => onPickIssue(i.signals[0] ?? null, i.joints[0] ?? null)}
                >
                  {i.message}
                </button>
              </li>
            ))}
          </ul>
        </div>
      ) : view && view.signals.length > 0 ? (
        <p className="kr-small" data-testid="signal-check-ok">
          検査：問題なし（信号間隔・警標・軌道回路の区切り）
        </p>
      ) : null}
    </section>
  );
}

type SignalProps = {
  s: SignalView;
  segLength: number | null;
  busy: boolean;
  onSave: (u: UpdateSignalInput) => void;
  onDelete: () => void;
};

/** 選んだ信号機 */
export function SignalInspector({ s, segLength, busy, onSave, onDelete }: SignalProps) {
  const [name, setName] = useState(s.name);
  const [kind, setKind] = useState<SignalKindCode>(s.kind);
  const [aspects, setAspects] = useState<AspectSet>(s.aspects);
  const [dir, setDir] = useState(s.dir);
  const [at, setAt] = useState(String(Math.round(s.at_m * 10) / 10));
  useEffect(() => {
    setName(s.name);
    setKind(s.kind);
    setAspects(s.aspects);
    setDir(s.dir);
    setAt(String(Math.round(s.at_m * 10) / 10));
  }, [s]);
  const nameLen = [...name.trim()].length;
  const nameOk = nameLen >= 1 && nameLen <= 30;
  const atNum = Number(at);
  const atOk =
    at.trim() !== "" &&
    Number.isFinite(atNum) &&
    atNum >= 0 &&
    (segLength === null || atNum <= segLength);
  const changed =
    name.trim() !== s.name ||
    kind !== s.kind ||
    aspects !== s.aspects ||
    dir !== s.dir ||
    (atOk && Math.abs(atNum - s.at_m) > 0.05);
  return (
    <section className="kr-track" aria-label="信号機">
      <h2>信号機：{s.name}</h2>
      <p className="kr-small">
        {s.kind_label}信号・線路 {s.segment}・{s.origin === "auto" ? "自動で置いたもの" : "手動"}
      </p>
      <div className="kr-form">
        <label>
          名前
          <input
            aria-label="信号機の名前"
            aria-invalid={!nameOk}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <label>
          種別
          <select
            aria-label="信号機の種別"
            value={kind}
            onChange={(e) => setKind(e.target.value as SignalKindCode)}
          >
            {SIGNAL_KINDS.map(([c, l]) => (
              <option key={c} value={c}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          現示体系
          <select
            aria-label="信号機の現示体系"
            value={aspects}
            onChange={(e) => setAspects(e.target.value as AspectSet)}
          >
            {ASPECT_SETS.map(([c, l]) => (
              <option key={c} value={c}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          向き
          <select
            aria-label="信号機の向き"
            value={dir}
            onChange={(e) => setDir(e.target.value as "ab" | "ba")}
          >
            <option value="ab">線路の a 端 → b 端</option>
            <option value="ba">線路の b 端 → a 端</option>
          </select>
        </label>
        <label>
          位置（a 端から m）
          <input
            aria-label="信号機の位置"
            inputMode="decimal"
            aria-invalid={!atOk}
            value={at}
            onChange={(e) => setAt(e.target.value)}
          />
        </label>
      </div>
      {!nameOk ? <p className="kr-warn">名前は 1〜30 文字で入れてください。</p> : null}
      {!atOk ? (
        <p className="kr-warn">
          位置は 0〜{segLength !== null ? Math.round(segLength) : "線路の長さ"} m で入れてください。
        </p>
      ) : null}
      <p className="kr-small" aria-label="現示の並び">
        停止信号から手前へ：{s.chain.join(" ← ")}
      </p>
      <div className="kr-row">
        <button
          type="button"
          disabled={busy || !changed || !atOk || !nameOk}
          onClick={() =>
            onSave({
              id: s.id,
              name: name.trim(),
              kind,
              aspects,
              dir,
              at_m: atNum,
            })
          }
        >
          信号機を保存
        </button>
        <button type="button" disabled={busy} onClick={onDelete}>
          信号機を消す
        </button>
      </div>
      <p className="kr-small">直した信号機は手動になり、自動配置で動きません。</p>
    </section>
  );
}

type JointProps = {
  j: JointView;
  tvdName: string | null;
  busy: boolean;
  onDelete: () => void;
};

/** 選んだ継目 */
export function JointInspector({ j, tvdName, busy, onDelete }: JointProps) {
  return (
    <section className="kr-track" aria-label="継目">
      <h2>継目</h2>
      <p className="kr-small">
        線路 {j.segment} の {Math.round(j.at_m)} m・
        {j.origin === "auto" ? "自動で置いたもの" : "手動"}
        {tvdName ? `・a 端側の軌道回路 ${tvdName}` : ""}
      </p>
      <div className="kr-row">
        <button type="button" disabled={busy} onClick={onDelete}>
          継目を消す（軌道回路をつなぐ）
        </button>
      </div>
    </section>
  );
}

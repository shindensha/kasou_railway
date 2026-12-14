// 配線能力（T-206）・配線テンプレート（T-205）・留置計画（T-213）の画面部品。
// trace: T-205, T-206, T-213
import { useEffect, useState } from "react";
import type {
  Capability,
  CapabilityView,
  StablingInput,
  StablingResult,
  TemplateView,
} from "../ipc";

const yesNo = (b: boolean) => (b ? "可" : "不可");
const speedText = (v: number | null) => (v === null ? "制限なし" : `${v} km/h`);

/** 配線図の上に出すバッジ（交換・同時進入・1線スルー・追越し・折返し） */
export function CapabilityBadges({ c }: { c: Capability }) {
  const items: [string, boolean | null][] = [
    ["交換", c.cross ? c.cross.possible : null],
    ["同時進入", c.cross ? c.cross.simultaneous : null],
    ["1線スルー", c.cross ? c.cross.through_track : null],
    ["追越し A→B", c.overtake_ab !== null],
    ["追越し B→A", c.overtake_ba !== null],
    ["折返し A", c.turnback_a !== null],
    ["折返し B", c.turnback_b !== null],
  ];
  return (
    <ul className="kr-badges" aria-label="配線能力">
      {items.map(([label, v]) => (
        <li key={label} className={v === null ? "is-na" : v ? "is-yes" : "is-no"}>
          {label}：{v === null ? "対象外" : yesNo(v)}
        </li>
      ))}
    </ul>
  );
}

type CapProps = {
  view: CapabilityView | null;
  len: number;
  onLen: (len: number) => void;
  /** 線路の表示名（番線名） */
  nameOf?: (segment: number) => string;
};

/** 配線能力の詳細（列車長を変えて判定する） */
export function CapabilityDetail({ view, len, onLen, nameOf }: CapProps) {
  const nm = nameOf ?? ((id: number) => `線路 ${id}`);
  const [text, setText] = useState(String(len));
  useEffect(() => {
    setText(String(len));
  }, [len]);
  const n = text.trim() === "" ? NaN : Number(text);
  const ok = Number.isFinite(n) && n >= 10 && n <= 2000;
  const c = view?.capability;
  return (
    <section className="kr-track" aria-label="配線能力の判定">
      <h2>配線能力</h2>
      <div className="kr-form">
        <label>
          列車長
          <input
            aria-label="判定する列車長"
            inputMode="decimal"
            value={text}
            aria-invalid={!ok}
            onChange={(e) => setText(e.target.value)}
            onBlur={() => ok && n !== len && onLen(n)}
            onKeyDown={(e) => e.key === "Enter" && ok && onLen(n)}
          />
          <span className="kr-small">m</span>
        </label>
      </div>
      {c ? (
        <>
          <CapabilityBadges c={c} />
          <dl className="kv">
            <dt>駅の入口</dt>
            <dd>
              A 側 {c.entries_a}・B 側 {c.entries_b}
              {c.cross === null ? "（複線のため単線の交換は対象外）" : ""}
            </dd>
            {c.cross?.possible ? (
              <>
                <dt>行き違える番線</dt>
                <dd>{c.cross.pairs.length} 組</dd>
              </>
            ) : null}
            <dt>追越し A→B</dt>
            <dd>
              {c.overtake_ab
                ? `${nm(c.overtake_ab.wait)} で待避、通過 ${speedText(c.overtake_ab.pass_speed_kmh)}`
                : "不可"}
            </dd>
            <dt>追越し B→A</dt>
            <dd>
              {c.overtake_ba
                ? `${nm(c.overtake_ba.wait)} で待避、通過 ${speedText(c.overtake_ba.pass_speed_kmh)}`
                : "不可"}
            </dd>
          </dl>
          {view && (view.yard.arrival_departure > 0 || view.yard.classification > 0) ? (
            <p className="kr-small" data-testid="yard-summary">
              着発線 {view.yard.arrival_departure} 本・仕訳線 {view.yard.classification} 本（収容 約{" "}
              {view.yard.classification_cars} 両、貨車1両 15 m で換算）
            </p>
          ) : null}
          <p className="kr-small">
            A 側・B 側は配線図の左・右です。交換は単線の両側から入った列車が別々の番線（有効長 ≥
            列車長）に止まって行き違えるか、同時進入は止まった先の過走余裕 100 m
            が相手の経路にかからないか（安全側線なら可）で判定します。
          </p>
        </>
      ) : null}
    </section>
  );
}

type TplProps = {
  templates: TemplateView[];
  busy: boolean;
  onApply: (id: string) => void;
};

const NEED_LABEL: Record<TemplateView["need"], string> = {
  single: "単線の駅",
  double: "複線の駅",
  any: "単線・複線",
  terminal: "線路の終端がある駅",
};

/** 配線テンプレートを当てはめる */
export function TemplatePanel({ templates, busy, onApply }: TplProps) {
  const [id, setId] = useState(templates[0]?.id ?? "");
  const t = templates.find((x) => x.id === id) ?? templates[0];
  if (!t) return null;
  return (
    <section className="kr-track" aria-label="配線テンプレート">
      <h2>配線テンプレート</h2>
      <div className="kr-row">
        <select aria-label="テンプレート" value={t.id} onChange={(e) => setId(e.target.value)}>
          {templates.map((x) => (
            <option key={x.id} value={x.id}>
              {x.name}
            </option>
          ))}
        </select>
        <button type="button" disabled={busy} onClick={() => onApply(t.id)}>
          この駅に置く
        </button>
      </div>
      <p className="kr-small">
        {t.description}。{NEED_LABEL[t.need]}で、駅エリアの中の本線が {t.min_len_m} m 以上必要です。
        番線は本線の線形に合わせて地図の線路網にも作られ、全体を1回の「元に戻す」で取り消せます。
      </p>
    </section>
  );
}

type StablingProps = {
  tracks: CapabilityView["yard"]["stabling"];
  consists: { name: string; length_m: number }[];
  busy: boolean;
  results: StablingResult[] | null;
  onCheck: (i: StablingInput) => void;
};

type Row = { consist: string; order: string };

/** 留置計画の検査（収容超過・出庫の順、STN-015） */
export function StablingPlanner({ tracks: all, consists, busy, results, onCheck }: StablingProps) {
  const [plan, setPlan] = useState<Record<number, Row[]>>({});
  if (all.length === 0) return null;
  // 判定の列車長で1本も入らない区間（分岐器の間の短い区間など）は出さない
  const tracks = all.filter((t) => t.capacity > 0);
  const hidden = all.length - tracks.length;
  const rows = (s: number) => plan[s] ?? [];
  const setRows = (s: number, r: Row[]) => setPlan((p) => ({ ...p, [s]: r }));
  const orderNum = (s: string) => (s.trim() === "" ? NaN : Number(s));
  const orderOk = (s: string) => {
    const n = orderNum(s);
    return Number.isInteger(n) && n >= 0;
  };
  const resolveConsist = (name: string) => consists.find((x) => x.name === name) ?? consists[0];
  const input: StablingInput = {
    tracks: tracks
      .filter((t) => rows(t.segment).length > 0)
      .map((t) => ({
        segment: t.segment,
        consists: rows(t.segment).map((r) => {
          const c = resolveConsist(r.consist);
          return {
            name: c?.name ?? r.consist,
            length_m: c?.length_m ?? 0,
            depart_order: orderNum(r.order),
          };
        }),
      })),
  };
  const valid =
    input.tracks.length > 0 &&
    input.tracks.every((t) =>
      t.consists.every(
        (c) => c.length_m > 0 && Number.isInteger(c.depart_order) && c.depart_order >= 0,
      ),
    );
  return (
    <section className="kr-track" aria-label="留置計画">
      <h2>留置計画</h2>
      <p className="kr-small">
        留置線ごとに、奥（車止め側）から手前の順に編成を並べ、出庫の順（小さいほど先）を入れます。
        {hidden > 0 ? `判定の列車長で1本も入らない区間（${hidden}）は出していません。` : ""}
      </p>
      {consists.length === 0 ? (
        <p className="kr-muted">走れる編成がありません（「車両」で編成を作ってください）。</p>
      ) : (
        tracks.map((t) => (
          <div
            key={t.segment}
            className="kr-stabling"
            aria-label={`留置線 ${t.number || t.segment}`}
          >
            <strong>{t.number || `線路 ${t.segment}`}</strong>
            <span className="kr-small">
              {" "}
              有効長 {Math.round(t.effective_len_m)} m・収容 {t.capacity} 本（判定の列車長で）・
              {t.access === "one_end" ? "行き止まり" : "両端から出入り"}
            </span>
            {rows(t.segment).map((r, i) => (
              <div className="kr-row" key={i}>
                <select
                  aria-label={`${t.number || t.segment} の ${i + 1} 番目の編成`}
                  value={resolveConsist(r.consist)?.name ?? ""}
                  onChange={(e) =>
                    setRows(
                      t.segment,
                      rows(t.segment).map((x, j) =>
                        j === i ? { ...x, consist: e.target.value } : x,
                      ),
                    )
                  }
                >
                  {consists.map((c) => (
                    <option key={c.name} value={c.name}>
                      {c.name}（{Math.round(c.length_m)} m）
                    </option>
                  ))}
                </select>
                <input
                  className="kr-num"
                  aria-label={`${t.number || t.segment} の ${i + 1} 番目の出庫順`}
                  inputMode="numeric"
                  aria-invalid={!orderOk(r.order)}
                  value={r.order}
                  onChange={(e) =>
                    setRows(
                      t.segment,
                      rows(t.segment).map((x, j) =>
                        j === i ? { ...x, order: e.target.value } : x,
                      ),
                    )
                  }
                />
                <button
                  type="button"
                  aria-label={`${t.number || t.segment} の ${i + 1} 番目を外す`}
                  onClick={() =>
                    setRows(
                      t.segment,
                      rows(t.segment).filter((_, j) => j !== i),
                    )
                  }
                >
                  ×
                </button>
              </div>
            ))}
            <button
              type="button"
              onClick={() =>
                setRows(t.segment, [
                  ...rows(t.segment),
                  { consist: consists[0]!.name, order: String(rows(t.segment).length) },
                ])
              }
            >
              編成を足す
            </button>
          </div>
        ))
      )}
      <button type="button" disabled={!valid || busy} onClick={() => onCheck(input)}>
        留置計画を調べる
      </button>
      {results ? (
        <ul className="kr-issues" aria-label="留置計画の結果">
          {results.map((r) =>
            r.issues.length === 0 ? (
              <li key={r.segment} className="ok">
                {r.number || `線路 ${r.segment}`}：問題なし（{Math.round(r.used_m)} /{" "}
                {Math.round(r.effective_len_m)} m）
              </li>
            ) : (
              r.issues.map((x, i) => (
                <li key={`${r.segment}-${i}`} className="ng">
                  {r.number || `線路 ${r.segment}`}：{x}
                </li>
              ))
            ),
          )}
        </ul>
      ) : null}
    </section>
  );
}

// 貨物駅の構内（FT-401、F05 §1・§2・§7）：操車場・引き込み線・コンテナホームの区画を足し、荷役区間を拠点と
// 結び付ける。区画の線路は本物の番線で、線路の用途から区画が決まる。
// trace: FT-401
import { useState } from "react";
import type { DockInput, FacilityView, SpotInput, TrackSpan, ZoneInput, ZoneKind } from "../ipc";

const num = (s: string) => (s.trim() === "" ? NaN : Number(s));
const r0 = (x: number) => String(Math.round(x));
const km = (m: number) => `${(m / 1000).toFixed(1)} km`;
const afterSave = (r: void | Promise<boolean>, close: () => void) => {
  if (r && typeof r.then === "function") {
    void r.then((ok) => {
      if (ok !== false) close();
    });
  } else {
    close();
  }
};

const KINDS: [ZoneKind, string, string][] = [
  ["yard", "操車場（仕訳線）", "貨車を行先別に集める線を並べます"],
  ["siding", "引き込み線（荷役線）", "貨車に積み込む線。工場の敷地の中か 200 m 以内に置きます"],
  [
    "container",
    "コンテナホーム",
    "コンテナを積み卸しする線（2本ならホームの両側）。工場の隣でなくてかまいません",
  ],
];
const MAX: Record<ZoneKind, number> = { yard: 16, siding: 4, container: 2 };

type Props = {
  view: FacilityView;
  /** 配線図で選んでいる線路（区画の分岐元・荷役区間の既定に使う） */
  track: number | null;
  /** 分岐元の既定（駅の中の最も長い本線） */
  main: number | null;
  busy: boolean;
  showCatchment: boolean;
  onShowCatchment: (on: boolean) => void;
  onAddZone: (i: ZoneInput) => void;
  onSaveSpot: (i: SpotInput) => void | Promise<boolean>;
  onDeleteSpot: (id: number) => void | Promise<boolean>;
  onSaveDock: (i: DockInput) => void | Promise<boolean>;
  onDeleteDock: (id: number) => void | Promise<boolean>;
  onPickTrack: (segment: number) => void;
};

export function FacilityPanel(p: Props) {
  const v = p.view;
  // null は閉じている、0 は新しい荷役区間・ホーム
  const [spot, setSpot] = useState<number | null>(null);
  const [dock, setDock] = useState<number | null>(null);
  const spotOf = v.spots.find((x) => x.id === spot);
  const dockOf = v.docks.find((x) => x.id === dock);
  return (
    <section className="kr-track kr-facility" aria-label="貨物駅の構内">
      <h2>貨物駅の構内</h2>
      {v.zones.length === 0 ? (
        <p className="kr-muted">
          区画がありません。下の「区画を足す」で、操車場・引き込み線・コンテナホームを置けます（1つの駅にいくつでも）。
        </p>
      ) : (
        <ul className="kr-badges" aria-label="構内の区画">
          {v.zones.map((z) => (
            <li key={z.kind} className={z.tracks.every((t) => t.reachable) ? "is-yes" : "is-no"}>
              {z.label}：{z.count} 本・約 {z.cars} 両
              {z.tracks.every((t) => t.reachable) ? "" : "（本線とつながっていない線路があります）"}
            </li>
          ))}
        </ul>
      )}
      <ZoneForm key={`${v.station}-${p.track ?? p.main}-${v.tracks.length}`} {...p} />

      <h3>荷役区間（{v.spots.length}）</h3>
      <ul className="kr-facility-list" aria-label="荷役区間の一覧">
        {v.spots.map((s) => (
          <li key={s.id}>
            <button type="button" className="kr-link" onClick={() => p.onPickTrack(s.segment)}>
              {s.name}
            </button>
            （{s.track}、{r0(s.to_m - s.from_m)} m）→{" "}
            {s.site ? (
              <strong>
                {s.site.name}（{s.site.recipe_name}、
                {s.site.distance_m < 1 ? "敷地の中" : `${r0(s.site.distance_m)} m`}）
              </strong>
            ) : (
              "拠点なし"
            )}{" "}
            <button
              type="button"
              aria-label={`荷役区間 ${s.name} を直す`}
              onClick={() => setSpot(spot === s.id ? null : s.id)}
            >
              直す
            </button>
            {s.issues.map((x) => (
              <div key={x} className="kr-warn">
                {x}
              </div>
            ))}
          </li>
        ))}
      </ul>
      {spot === null ? (
        <button type="button" onClick={() => setSpot(0)}>
          荷役区間を置く
        </button>
      ) : (
        <SpotForm
          key={`spot-${spot}-${JSON.stringify(spotOf ?? p.track)}`}
          view={v}
          id={spotOf ? spotOf.id : null}
          track={p.track}
          busy={p.busy}
          onSave={(i) => afterSave(p.onSaveSpot(i), () => setSpot(null))}
          onDelete={(id) => afterSave(p.onDeleteSpot(id), () => setSpot(null))}
          onClose={() => setSpot(null)}
        />
      )}

      <h3>コンテナホーム（{v.docks.length}）</h3>
      <ul className="kr-facility-list" aria-label="コンテナホームの一覧">
        {v.docks.map((d) => (
          <li key={d.id}>
            <button
              type="button"
              className="kr-link"
              onClick={() => d.tracks[0] && p.onPickTrack(d.tracks[0].segment)}
            >
              {d.name}
            </button>
            （{d.track_names.join("・")}、{r0(Math.max(0, ...d.tracks.map((t) => t.to_m - t.from_m)))}{" "}
            m）
            {d.es ? <span className="kr-tag">着発線に面する</span> : null}{" "}
            <button
              type="button"
              aria-label={`コンテナホーム ${d.name} を直す`}
              onClick={() => setDock(dock === d.id ? null : d.id)}
            >
              直す
            </button>
            {d.issues.map((x) => (
              <div key={x} className="kr-warn">
                {x}
              </div>
            ))}
          </li>
        ))}
      </ul>
      {dock === null ? (
        <button type="button" onClick={() => setDock(0)}>
          コンテナホームを置く
        </button>
      ) : (
        <DockForm
          key={`dock-${dock}-${JSON.stringify(dockOf ?? p.track)}`}
          view={v}
          id={dockOf ? dockOf.id : null}
          track={p.track}
          busy={p.busy}
          onSave={(i) => afterSave(p.onSaveDock(i), () => setDock(null))}
          onDelete={(id) => afterSave(p.onDeleteDock(id), () => setDock(null))}
          onClose={() => setDock(null)}
        />
      )}
      {v.docks.length > 0 ? (
        <>
          <label className="kr-check">
            <input
              type="checkbox"
              checked={p.showCatchment}
              onChange={(e) => p.onShowCatchment(e.target.checked)}
            />
            集配圏を地図に出す
          </label>
          <details>
            <summary>
              集配圏の拠点（{v.catchment_total}、道路で約 {v.catchment_km} km まで）
            </summary>
            {v.catchment.length === 0 ? (
              <p className="kr-muted">コンテナで運ぶ品目を扱う拠点がありません。</p>
            ) : (
              <ul aria-label="集配圏の拠点">
                {v.catchment.map((s) => (
                  <li key={s.id}>
                    {s.name}（{s.recipe_name}）約 {km(s.distance_m)}
                  </li>
                ))}
              </ul>
            )}
          </details>
        </>
      ) : null}
    </section>
  );
}

function ZoneForm(p: Props) {
  const { view: v } = p;
  const [kind, setKind] = useState<ZoneKind>("siding");
  // 続けて区画を足せるよう、区画の線路を選んでいるとき（足した直後など）は本線から分岐させる
  const inZone = v.zones.some((z) => z.tracks.some((t) => t.segment === p.track));
  const [seg, setSeg] = useState((inZone ? null : p.track) ?? p.main ?? v.tracks[0]?.segment ?? 0);
  const t = v.tracks.find((x) => x.segment === seg);
  const len = t?.length_m ?? 0;
  const [from, setFrom] = useState(r0(len * 0.1));
  const [to, setTo] = useState(r0(len * 0.9));
  const [side, setSide] = useState<ZoneInput["side"]>("auto");
  const [count, setCount] = useState("1");
  const [ends, setEnds] = useState<ZoneInput["ends"]>("start");
  const [prefix, setPrefix] = useState("");
  const n = num(count);
  const ok =
    t !== undefined &&
    Number.isInteger(n) &&
    n >= 1 &&
    n <= MAX[kind] &&
    num(from) >= 0 &&
    num(to) <= len &&
    num(to) > num(from);
  return (
    <details className="kr-settings">
      <summary>区画を足す</summary>
      <div className="kr-form">
        <label>
          区画
          <select
            aria-label="足す区画"
            value={kind}
            onChange={(e) => {
              const k = e.target.value as ZoneKind;
              setKind(k);
              setEnds(k === "siding" ? "start" : "both");
              setCount(k === "yard" ? "4" : k === "container" ? "2" : "1");
            }}
          >
            {KINDS.map(([k, l]) => (
              <option key={k} value={k}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          分岐元の線路
          <select
            aria-label="分岐元の線路"
            value={seg}
            onChange={(e) => {
              const s = Number(e.target.value);
              const l = v.tracks.find((x) => x.segment === s)?.length_m ?? 0;
              setSeg(s);
              setFrom(r0(l * 0.1));
              setTo(r0(l * 0.9));
            }}
          >
            {v.tracks.map((x) => (
              <option key={x.segment} value={x.segment}>
                {x.name}（{r0(x.length_m)} m{x.outside ? "、駅の外" : ""}）
              </option>
            ))}
          </select>
        </label>
        <label>
          範囲 m
          <span>
            <input
              aria-label="区画の始まり"
              value={from}
              onChange={(e) => setFrom(e.target.value)}
            />
            〜
            <input aria-label="区画の終わり" value={to} onChange={(e) => setTo(e.target.value)} />
          </span>
        </label>
        <label>
          側
          <select
            aria-label="区画の側"
            value={side}
            onChange={(e) => setSide(e.target.value as ZoneInput["side"])}
          >
            <option value="auto">空いている側（自動）</option>
            <option value="left">左</option>
            <option value="right">右</option>
          </select>
        </label>
        <label>
          本数（{MAX[kind]} まで）
          <input aria-label="区画の本数" value={count} onChange={(e) => setCount(e.target.value)} />
        </label>
        <label>
          つなぎ方
          <select
            aria-label="区画のつなぎ方"
            value={ends}
            onChange={(e) => setEnds(e.target.value as ZoneInput["ends"])}
          >
            <option value="both">両端をつなぐ</option>
            <option value="start">始まりの側だけ（先は車止め）</option>
            <option value="end">終わりの側だけ（手前は車止め）</option>
          </select>
        </label>
        <label>
          番線名の頭
          <input
            aria-label="番線名の頭"
            value={prefix}
            placeholder="（自動）"
            onChange={(e) => setPrefix(e.target.value)}
          />
        </label>
      </div>
      <p className="kr-small">{KINDS.find(([k]) => k === kind)?.[2]}。</p>
      <button
        type="button"
        disabled={p.busy || !ok}
        onClick={() =>
          p.onAddZone({
            station: v.station,
            kind,
            segment: seg,
            from_m: num(from),
            to_m: num(to),
            side,
            tracks: n,
            ends,
            prefix: prefix.trim(),
          })
        }
      >
        区画を置く
      </button>
    </details>
  );
}

/** 線路と範囲の入力 */
function SpanFields(p: {
  view: FacilityView;
  label: string;
  value: { segment: number; from: string; to: string };
  onChange: (v: { segment: number; from: string; to: string }) => void;
}) {
  const v = p.value;
  return (
    <>
      <label>
        {p.label}
        <select
          aria-label={p.label}
          value={v.segment}
          onChange={(e) => p.onChange(defaults(p.view, Number(e.target.value)))}
        >
          <option value={0}>（なし）</option>
          {p.view.tracks.map((x) => (
            <option key={x.segment} value={x.segment}>
              {x.name}（{r0(x.length_m)} m{x.outside ? "、駅の外" : ""}）
            </option>
          ))}
        </select>
      </label>
      {v.segment !== 0 ? (
        <label>
          範囲 m
          <span>
            <input
              aria-label={`${p.label}の始まり`}
              value={v.from}
              onChange={(e) => p.onChange({ ...v, from: e.target.value })}
            />
            〜
            <input
              aria-label={`${p.label}の終わり`}
              value={v.to}
              onChange={(e) => p.onChange({ ...v, to: e.target.value })}
            />
          </span>
        </label>
      ) : null}
    </>
  );
}

/** 線路を選んだときの範囲の既定（荷役に使える範囲） */
function defaults(v: FacilityView, segment: number) {
  const t = v.tracks.find((x) => x.segment === segment);
  const u = t?.usable;
  return {
    segment: t ? segment : 0,
    from: u ? String(u.from_m) : "0",
    to: u ? String(u.to_m) : String(Math.floor(t?.length_m ?? 0)),
  };
}
const fieldsOf = (t: TrackSpan) => ({
  segment: t.segment,
  from: String(t.from_m),
  to: String(t.to_m),
});
const spanOf = (f: { segment: number; from: string; to: string }): TrackSpan => ({
  segment: f.segment,
  from_m: num(f.from),
  to_m: num(f.to),
});
const spanOk = (f: { segment: number; from: string; to: string }) =>
  f.segment !== 0 && num(f.to) - num(f.from) >= 15 && num(f.from) >= 0;

type FormProps<T> = {
  view: FacilityView;
  /** null なら新しく置く */
  id: number | null;
  track: number | null;
  busy: boolean;
  onSave: (i: T) => void;
  onDelete: (id: number) => void;
  onClose: () => void;
};

function SpotForm(p: FormProps<SpotInput>) {
  const s = p.view.spots.find((x) => x.id === p.id);
  const [name, setName] = useState(s?.name ?? `荷役区間${p.view.spots.length + 1}`);
  const [f, setF] = useState(s ? fieldsOf(s) : defaults(p.view, p.track ?? 0));
  // 選んだ拠点が 200 m 以内になくなった場合は「自動」に合わせる（表示と送信値の不一致を防ぐ）
  const validChosen = s?.chosen != null && s.near.some((x) => x.id === s.chosen) ? s.chosen : 0;
  const [site, setSite] = useState(validChosen);
  return (
    <div className="kr-draw" role="group" aria-label="荷役区間の設定">
      <div className="kr-form">
        <label>
          名前
          <input
            aria-label="荷役区間の名前"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <SpanFields view={p.view} label="荷役区間の線路" value={f} onChange={setF} />
        <label>
          結び付ける拠点
          <select
            aria-label="結び付ける拠点"
            value={site}
            onChange={(e) => setSite(Number(e.target.value))}
          >
            <option value={0}>（自動：最も近い拠点）</option>
            {(s?.near ?? []).map((x) => (
              <option key={x.id} value={x.id}>
                {x.name}（{r0(x.distance_m)} m）
              </option>
            ))}
          </select>
        </label>
      </div>
      <div className="kr-row">
        <button
          type="button"
          disabled={p.busy || !spanOk(f) || name.trim() === ""}
          onClick={() =>
            p.onSave({
              id: p.id,
              station: p.view.station,
              name: name.trim(),
              ...spanOf(f),
              site: site === 0 ? null : site,
            })
          }
        >
          荷役区間を保存
        </button>
        {p.id !== null ? (
          <button type="button" disabled={p.busy} onClick={() => p.onDelete(p.id!)}>
            荷役区間を消す
          </button>
        ) : null}
        <button type="button" onClick={p.onClose}>
          やめる
        </button>
      </div>
    </div>
  );
}

function DockForm(p: FormProps<DockInput>) {
  const d = p.view.docks.find((x) => x.id === p.id);
  const none = { segment: 0, from: "0", to: "0" };
  const [name, setName] = useState(d?.name ?? `ホーム${p.view.docks.length + 1}`);
  const [a, setA] = useState(d?.tracks[0] ? fieldsOf(d.tracks[0]) : defaults(p.view, p.track ?? 0));
  const [b, setB] = useState(d?.tracks[1] ? fieldsOf(d.tracks[1]) : none);
  const ok = spanOk(a) && (b.segment === 0 || spanOk(b)) && name.trim() !== "";
  return (
    <div className="kr-draw" role="group" aria-label="コンテナホームの設定">
      <div className="kr-form">
        <label>
          名前
          <input
            aria-label="コンテナホームの名前"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <SpanFields view={p.view} label="荷役線" value={a} onChange={setA} />
        <SpanFields view={p.view} label="反対側の荷役線" value={b} onChange={setB} />
      </div>
      <div className="kr-row">
        <button
          type="button"
          disabled={p.busy || !ok}
          onClick={() =>
            p.onSave({
              id: p.id,
              station: p.view.station,
              name: name.trim(),
              tracks: [a, b].filter((x) => x.segment !== 0).map(spanOf),
            })
          }
        >
          コンテナホームを保存
        </button>
        {p.id !== null ? (
          <button type="button" disabled={p.busy} onClick={() => p.onDelete(p.id!)}>
            コンテナホームを消す
          </button>
        ) : null}
        <button type="button" onClick={p.onClose}>
          やめる
        </button>
      </div>
    </div>
  );
}

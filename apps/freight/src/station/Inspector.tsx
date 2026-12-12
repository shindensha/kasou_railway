// 配線図で選んだものの属性（T-201〜T-204・FT-003）：線路の番線名・種別・用途とホーム・番線の追加、
// 分岐器の番数・制限速度、ホームの範囲・有効長。どれも保存すると1つの「元に戻す」操作になる。
// trace: T-201, T-202, T-203, T-204, FT-003
import { useEffect, useState } from "react";
import type {
  AddTrackInput,
  PlatformInput,
  PlatformView,
  RoleInput,
  SwitchView,
  TrackView,
} from "../ipc";
import { TRACK_CLASSES, TRACK_USES, classLabel, trackName } from "./labels";

const num = (s: string) => (s.trim() === "" ? NaN : Number(s));
const r0 = (x: number) => String(Math.round(x));

// ---- 線路 ----

type TrackProps = {
  track: TrackView;
  station: number;
  busy: boolean;
  onRole: (i: RoleInput) => void;
  onAddPlatform: (i: PlatformInput) => void;
  onAddTrack: (i: AddTrackInput) => void;
};

export function TrackInspector({
  track,
  station,
  busy,
  onRole,
  onAddPlatform,
  onAddTrack,
}: TrackProps) {
  const [number, setNumber] = useState(track.number);
  const [cls, setCls] = useState(track.class);
  const [uses, setUses] = useState<string[]>(track.uses);
  const key = JSON.stringify([track.id, track.number, track.class, track.uses]);
  useEffect(() => {
    setNumber(track.number);
    setCls(track.class);
    setUses(track.uses);
  }, [key]); // eslint-disable-line react-hooks/exhaustive-deps
  const toggle = (u: string) =>
    setUses((xs) => (xs.includes(u) ? xs.filter((x) => x !== u) : [...xs, u]));
  const dirty =
    JSON.stringify([number, cls, [...uses].sort()]) !==
    JSON.stringify([track.number, track.class, [...track.uses].sort()]);

  // ホームの追加
  const [pf, setPf] = useState(r0(track.length_m * 0.2));
  const [pt, setPt] = useState(r0(track.length_m * 0.8));
  const [pside, setPside] = useState<"left" | "right">("left");
  const [peff, setPeff] = useState("");
  const pOk =
    num(pf) >= 0 &&
    num(pt) <= track.length_m &&
    num(pt) - num(pf) >= 10 &&
    (peff.trim() === "" || (num(peff) >= 10 && num(peff) <= track.length_m));

  // 番線の追加
  const [af, setAf] = useState(r0(track.length_m * 0.2));
  const [at, setAt] = useState(r0(track.length_m * 0.8));
  const [aside, setAside] = useState<"left" | "right">("left");
  const [anum, setAnum] = useState("10");
  const [aends, setAends] = useState("both");
  const [acls, setAcls] = useState("submain");
  const [aname, setAname] = useState("");
  useEffect(() => {
    setPf(r0(track.length_m * 0.2));
    setPt(r0(track.length_m * 0.8));
    setAf(r0(track.length_m * 0.2));
    setAt(r0(track.length_m * 0.8));
  }, [track.id, track.length_m]);
  const anumN = num(anum);
  const aOk =
    num(af) >= 1 &&
    num(at) <= track.length_m - 1 &&
    num(at) > num(af) &&
    Number.isInteger(anumN) &&
    anumN >= 4 &&
    anumN <= 40;

  return (
    <section className="kr-track" aria-label={`線路 ${track.id} の属性`}>
      <h2>{trackName(track)}</h2>
      <p className="kr-small">
        線路 {track.id}・{Math.round(track.length_m)} m・{classLabel(track.class)}
        {track.parallel ? "・並行線" : ""}・進路の既定優先度 {track.priority}（小さいほど優先）
      </p>
      <div className="kr-form">
        <label>
          番線名
          <input
            aria-label="番線名"
            value={number}
            placeholder="例：1番線"
            onChange={(e) => setNumber(e.target.value)}
          />
        </label>
        <label>
          種別
          <select aria-label="線路の種別" value={cls} onChange={(e) => setCls(e.target.value)}>
            {TRACK_CLASSES.map(([c, l]) => (
              <option key={c} value={c}>
                {l}
              </option>
            ))}
          </select>
        </label>
      </div>
      <fieldset className="kr-checks">
        <legend>用途</legend>
        {TRACK_USES.filter((u) => !u.freight).map((u) => (
          <label key={u.code}>
            <input
              type="checkbox"
              checked={uses.includes(u.code)}
              onChange={() => toggle(u.code)}
            />
            {u.label}
          </label>
        ))}
      </fieldset>
      <fieldset className="kr-checks">
        <legend>貨物の用途</legend>
        {TRACK_USES.filter((u) => u.freight).map((u) => (
          <label key={u.code}>
            <input
              type="checkbox"
              checked={uses.includes(u.code)}
              onChange={() => toggle(u.code)}
            />
            {u.label}
          </label>
        ))}
      </fieldset>
      <button
        type="button"
        disabled={!dirty || busy}
        onClick={() => onRole({ segment: track.id, number, uses, class: cls })}
      >
        種別・用途を保存
      </button>

      <h3>ホームを置く</h3>
      <div className="kr-form">
        <label>
          始まり
          <input
            aria-label="ホームの始まり"
            inputMode="decimal"
            value={pf}
            onChange={(e) => setPf(e.target.value)}
          />
          <span className="kr-small">m</span>
        </label>
        <label>
          終わり
          <input
            aria-label="ホームの終わり"
            inputMode="decimal"
            value={pt}
            onChange={(e) => setPt(e.target.value)}
          />
          <span className="kr-small">m</span>
        </label>
        <label>
          側
          <select
            aria-label="ホームの側"
            value={pside}
            onChange={(e) => setPside(e.target.value as "left" | "right")}
          >
            <option value="left">左（a→b に向かって）</option>
            <option value="right">右</option>
          </select>
        </label>
        <label>
          有効長
          <input
            aria-label="ホームの有効長"
            inputMode="decimal"
            value={peff}
            placeholder={`既定 ${Math.round(track.default_effective_len_m)}`}
            onChange={(e) => setPeff(e.target.value)}
          />
          <span className="kr-small">m</span>
        </label>
      </div>
      <p className="kr-small">
        有効長を空にすると、両端の分岐器の支障限界（線間 3.6 m の所）を除いた長さ（
        {Math.round(track.default_effective_len_m)} m）にします。
      </p>
      <button
        type="button"
        disabled={!pOk || busy}
        onClick={() =>
          onAddPlatform({
            id: null,
            station,
            segment: track.id,
            from_m: num(pf),
            to_m: num(pt),
            side: pside,
            group: "",
            effective_len_m: peff.trim() === "" ? null : num(peff),
          })
        }
      >
        ホームを置く
      </button>

      <h3>この線路から番線を足す</h3>
      <div className="kr-form">
        <label>
          分かれる所
          <input
            aria-label="番線の始まり"
            inputMode="decimal"
            value={af}
            onChange={(e) => setAf(e.target.value)}
          />
          <span className="kr-small">m</span>
        </label>
        <label>
          戻る所
          <input
            aria-label="番線の終わり"
            inputMode="decimal"
            value={at}
            onChange={(e) => setAt(e.target.value)}
          />
          <span className="kr-small">m</span>
        </label>
        <label>
          側
          <select
            aria-label="番線の側"
            value={aside}
            onChange={(e) => setAside(e.target.value as "left" | "right")}
          >
            <option value="left">左（a→b に向かって）</option>
            <option value="right">右</option>
          </select>
        </label>
        <label>
          分岐器
          <input
            aria-label="番線の分岐器の番数"
            inputMode="numeric"
            value={anum}
            onChange={(e) => setAnum(e.target.value)}
          />
          <span className="kr-small">番</span>
        </label>
        <label>
          つなぐ端
          <select
            aria-label="番線のつなぐ端"
            value={aends}
            onChange={(e) => setAends(e.target.value)}
          >
            <option value="both">両端（行き違い・待避）</option>
            <option value="start">分かれる所だけ（先は車止め）</option>
            <option value="end">戻る所だけ（手前は車止め）</option>
          </select>
        </label>
        <label>
          種別
          <select aria-label="番線の種別" value={acls} onChange={(e) => setAcls(e.target.value)}>
            {TRACK_CLASSES.map(([c, l]) => (
              <option key={c} value={c}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          名前
          <input
            aria-label="足す番線の名前"
            value={aname}
            placeholder="例：2番線"
            onChange={(e) => setAname(e.target.value)}
          />
        </label>
      </div>
      <p className="kr-small">
        線間 4 m
        で並行する線路を作り、分岐器で本線につなぎます。分岐器は直線区間に置きます（地図の線路網にも現れます）。
      </p>
      <button
        type="button"
        disabled={!aOk || busy}
        onClick={() =>
          onAddTrack({
            segment: track.id,
            from_m: num(af),
            to_m: num(at),
            side: aside,
            spacing_m: 4,
            number: num(anum),
            ends: aends,
            class: acls,
            name: aname.trim(),
          })
        }
      >
        番線を足す
      </button>
    </section>
  );
}

// ---- 分岐器（T-203） ----

type SwitchProps = {
  sw: SwitchView;
  busy: boolean;
  onNumber: (n: number) => void;
  onSpeed: (v: number | null) => void;
};

export function SwitchInspector({ sw, busy, onNumber, onSpeed }: SwitchProps) {
  const [v, setV] = useState(
    sw.info.speed_override_kmh === null ? "" : String(sw.info.speed_override_kmh),
  );
  useEffect(() => {
    setV(sw.info.speed_override_kmh === null ? "" : String(sw.info.speed_override_kmh));
  }, [sw.node, sw.info.speed_override_kmh]);
  const vn = num(v);
  return (
    <section className="kr-track" aria-label={`分岐器 ${sw.node} の属性`}>
      <h2>分岐器 {sw.node}</h2>
      <dl className="kv">
        <dt>開き方向</dt>
        <dd>{sw.hand_label}</dd>
        <dt>リード長</dt>
        <dd>約 {sw.info.lead_len_m.toFixed(1)} m</dd>
        <dt>分岐側の制限</dt>
        <dd data-testid="switch-speed">
          {sw.speed_kmh} km/h
          {sw.info.speed_override_kmh === null
            ? "（番数からの既定値）"
            : `（既定 ${sw.info.default_speed_kmh} km/h を上書き）`}
        </dd>
        <dt>線路</dt>
        <dd>
          先端 {sw.legs[0]}・定位 {sw.legs[1]}・反位 {sw.legs[2] ?? "—"}
        </dd>
      </dl>
      <div className="kr-form">
        <label>
          番数
          <select
            aria-label={`分岐器 ${sw.node} の番数`}
            value={sw.info.number}
            disabled={busy}
            onChange={(e) => onNumber(Number(e.target.value))}
          >
            {Array.from({ length: 37 }, (_, i) => i + 4).map((n) => (
              <option key={n} value={n}>
                {n}番
              </option>
            ))}
          </select>
        </label>
        <label>
          制限速度
          <input
            aria-label="分岐側の制限速度"
            inputMode="decimal"
            value={v}
            placeholder={`既定 ${sw.info.default_speed_kmh}`}
            aria-invalid={v !== "" && !(vn >= 5 && vn <= 200)}
            onChange={(e) => setV(e.target.value)}
          />
          <span className="kr-small">km/h</span>
        </label>
      </div>
      <div className="kr-row">
        <button
          type="button"
          disabled={busy || !(vn >= 5 && vn <= 200)}
          onClick={() => onSpeed(vn)}
        >
          制限速度を上書き
        </button>
        <button
          type="button"
          disabled={busy || sw.info.speed_override_kmh === null}
          onClick={() => onSpeed(null)}
        >
          既定値に戻す
        </button>
      </div>
    </section>
  );
}

// ---- ホーム（T-202） ----

type PlatformProps = {
  p: PlatformView;
  track: TrackView | undefined;
  busy: boolean;
  onSave: (i: PlatformInput) => void;
  onDelete: () => void;
};

export function PlatformInspector({ p, track, busy, onSave, onDelete }: PlatformProps) {
  const [f, setF] = useState(r0(p.from_m));
  const [t, setT] = useState(r0(p.to_m));
  const [side, setSide] = useState(p.side);
  const [eff, setEff] = useState(String(Math.round(p.effective_len_m * 10) / 10));
  const [group, setGroup] = useState(p.group);
  useEffect(() => {
    setF(r0(p.from_m));
    setT(r0(p.to_m));
    setSide(p.side);
    setEff(String(Math.round(p.effective_len_m * 10) / 10));
    setGroup(p.group);
  }, [p]);
  const len = track?.length_m ?? Infinity;
  const ok =
    num(f) >= 0 && num(t) <= len && num(t) - num(f) >= 10 && num(eff) >= 10 && num(eff) <= len;
  return (
    <section className="kr-track" aria-label={`ホーム ${p.id} の属性`}>
      <h2>ホーム（{track ? trackName(track) : `線路 ${p.segment}`}）</h2>
      <div className="kr-form">
        <label>
          始まり
          <input
            aria-label="ホームの始まり"
            inputMode="decimal"
            value={f}
            onChange={(e) => setF(e.target.value)}
          />
          <span className="kr-small">m</span>
        </label>
        <label>
          終わり
          <input
            aria-label="ホームの終わり"
            inputMode="decimal"
            value={t}
            onChange={(e) => setT(e.target.value)}
          />
          <span className="kr-small">m</span>
        </label>
        <label>
          側
          <select
            aria-label="ホームの側"
            value={side}
            onChange={(e) => setSide(e.target.value as "left" | "right")}
          >
            <option value="left">左（a→b に向かって）</option>
            <option value="right">右</option>
          </select>
        </label>
        <label>
          有効長
          <input
            aria-label="ホームの有効長"
            inputMode="decimal"
            value={eff}
            aria-invalid={!(num(eff) >= 10 && num(eff) <= len)}
            onChange={(e) => setEff(e.target.value)}
          />
          <span className="kr-small">m</span>
        </label>
        <label>
          組（島式）
          <input aria-label="ホームの組" value={group} onChange={(e) => setGroup(e.target.value)} />
        </label>
      </div>
      <p className="kr-small">停車できるのは、編成長＋停止余裕 5 m が有効長以下の列車です。</p>
      <div className="kr-row">
        <button
          type="button"
          disabled={!ok || busy}
          onClick={() =>
            onSave({
              id: p.id,
              station: p.station,
              segment: p.segment,
              from_m: num(f),
              to_m: num(t),
              side,
              group: group.trim(),
              effective_len_m: num(eff),
            })
          }
        >
          ホームを保存
        </button>
        <button type="button" disabled={busy} onClick={onDelete}>
          ホームを消す
        </button>
      </div>
    </section>
  );
}

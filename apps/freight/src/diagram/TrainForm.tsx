// 列車の作成・変更（T-401・T-402）：路線と向き・始発・終着・発車時刻・種別・編成・余裕率と、
// 途中駅の停車・通過・運転停車、番線、停車時間。時刻は保存のときに走行計算から決まる。
// trace: T-401, T-402
import { useState } from "react";
import type { DiagramView, StopEdit, TrainInput, TrainView } from "../ipc";
import { fmtTime, parseTime } from "./draw";

type Props = {
  view: DiagramView;
  /** 変更する列車（なければ新しい列車） */
  train: TrainView | null;
  busy: boolean;
  onSave: (t: TrainInput) => void;
  onCancel?: () => void;
};

type StopState = { kind: "stop" | "pass" | "opstop"; track: number | null; dwell: string };

export function TrainForm(p: Props) {
  const v = p.view;
  const t = p.train;
  const st = v.stations;
  const freightKind = v.kinds.find((k) => k.is_freight)?.id ?? v.kinds[0]?.id ?? 1;
  const [number, setNumber] = useState(t?.number ?? "");
  const [kind, setKind] = useState(t?.kind_id ?? freightKind);
  const [consist, setConsist] = useState<number | null>(
    t?.consist_id ?? v.consists[0]?.[0] ?? null,
  );
  const [reverse, setReverse] = useState(t?.reverse ?? false);
  const [from, setFrom] = useState<number | null>(
    t?.stops[0]?.station ?? (st.length ? st[0]!.id : null),
  );
  const [to, setTo] = useState<number | null>(
    t?.stops[t.stops.length - 1]?.station ?? (st.length ? st[st.length - 1]!.id : null),
  );
  const [dep, setDep] = useState(fmtTime(t?.stops[0]?.dep ?? 10 * 3_600_000, true));
  const [margin, setMargin] = useState(String(Math.round((t?.margin_rate ?? 0.05) * 100)));
  const [noAuto, setNoAuto] = useState(t?.no_auto ?? false);
  const [stops, setStops] = useState<Record<number, StopState>>(() => {
    const o: Record<number, StopState> = {};
    for (const s of t?.stops.slice(1, -1) ?? []) {
      o[s.station] = {
        kind: s.kind === "pass" ? "pass" : s.kind === "opstop" ? "opstop" : "stop",
        track: s.track,
        dwell: s.min_dwell_s == null ? "" : String(s.min_dwell_s),
      };
    }
    return o;
  });

  // 途中駅（路線の順、向きに合わせる）
  const sameLine = t == null || t.line_id === v.line_id;
  const ia = st.findIndex((s) => s.id === from);
  const ib = st.findIndex((s) => s.id === to);
  const orderOk = ia >= 0 && ib >= 0 && (reverse ? ia > ib : ia < ib);
  const middle = orderOk ? (reverse ? st.slice(ib + 1, ia).reverse() : st.slice(ia + 1, ib)) : [];
  const depMs = parseTime(dep);
  const marginN = Number(margin);
  const marginOk =
    margin.trim() !== "" && Number.isFinite(marginN) && marginN >= 0 && marginN <= 100;
  const parseDwell = (raw: string): number | null | "invalid" => {
    const s = raw.trim();
    if (s === "") return null;
    if (!/^\d+$/.test(s)) return "invalid";
    const n = Number(s);
    return Number.isSafeInteger(n) && n <= 86_400 ? n : "invalid";
  };
  const dwellOk = middle.every((s) => {
    const x = stops[s.id];
    return !x || parseDwell(x.dwell) !== "invalid";
  });
  const ok =
    sameLine &&
    number.trim() !== "" &&
    orderOk &&
    depMs != null &&
    consist != null &&
    v.line_id != null &&
    marginOk &&
    dwellOk;

  const save = () => {
    if (!ok || v.line_id == null || from == null || to == null || depMs == null) return;
    // 時刻表で固定した時刻（T-404）は、始発・向きが変わらない場合に発車時刻の差だけずらして保つ。
    // 途中駅と終着駅で役割が変わった駅や通過にした駅は固定を外す
    const sameOrigin = t != null && t.reverse === reverse && t.stops[0]?.station === from;
    const shift = depMs - (t?.stops[0]?.dep ?? depMs);
    const pinOf = (station: number, terminus: boolean) => {
      if (!sameOrigin) return null;
      const o = t.stops.find((x) => x.station === station);
      if (!o?.pinned || (o.kind === "terminus") !== terminus) return null;
      const at = terminus ? o.arr : o.dep;
      return at == null ? null : at + shift;
    };
    const edits: StopEdit[] = middle
      .filter((s) => stops[s.id])
      .map((s) => {
        const x = stops[s.id]!;
        const d = parseDwell(x.dwell);
        const e: StopEdit = {
          station: s.id,
          kind: x.kind,
          track: x.track,
          min_dwell_s: d === "invalid" ? null : d,
        };
        const pin = x.kind === "pass" ? null : pinOf(s.id, false);
        return pin == null ? e : { ...e, pinned_ms: pin };
      });
    const endPin = pinOf(to, true);
    if (endPin != null) edits.push({ station: to, pinned_ms: endPin });
    p.onSave({
      id: t?.id ?? null,
      number: number.trim(),
      kind_id: kind,
      name: t?.name ?? null,
      consist_id: consist,
      line_id: v.line_id,
      reverse,
      from_station: from,
      to_station: to,
      dep_ms: depMs,
      margin_rate: marginN / 100,
      no_auto: noAuto,
      stops: edits,
    });
  };

  const setStop = (id: number, patch: Partial<StopState>) =>
    setStops((s) => ({
      ...s,
      [id]: { ...(s[id] ?? { kind: "stop", track: null, dwell: "" }), ...patch },
    }));
  const kindDefault =
    v.kinds.find((k) => k.id === kind)?.default_stop_rule === "ends" ? "pass" : "stop";

  return (
    <div className="kr-form" aria-label={t ? `列車 ${t.number} の変更` : "新しい列車"}>
      <label>
        列車番号
        <input aria-label="列車番号" value={number} onChange={(e) => setNumber(e.target.value)} />
      </label>
      <label>
        種別
        <select aria-label="種別" value={kind} onChange={(e) => setKind(Number(e.target.value))}>
          {v.kinds.map((k) => (
            <option key={k.id} value={k.id}>
              {k.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        編成
        <select
          aria-label="編成"
          value={consist ?? ""}
          onChange={(e) => setConsist(e.target.value === "" ? null : Number(e.target.value))}
        >
          <option value="">（選ぶ）</option>
          {v.consists.map(([id, name]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
      </label>
      <label>
        <input type="checkbox" checked={reverse} onChange={(e) => setReverse(e.target.checked)} />
        上り（路線の終点から起点へ）
      </label>
      <label>
        始発駅
        <select
          aria-label="始発駅"
          value={from ?? ""}
          onChange={(e) => setFrom(Number(e.target.value))}
        >
          {st.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        終着駅
        <select
          aria-label="終着駅"
          value={to ?? ""}
          onChange={(e) => setTo(Number(e.target.value))}
        >
          {st.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        発車時刻
        <input aria-label="発車時刻" value={dep} onChange={(e) => setDep(e.target.value)} />
      </label>
      <label>
        余裕率 %
        <input aria-label="余裕率" value={margin} onChange={(e) => setMargin(e.target.value)} />
      </label>
      <label className="kr-check">
        <input type="checkbox" checked={noAuto} onChange={(e) => setNoAuto(e.target.checked)} />
        自動調整で変えない
      </label>
      {!sameLine ? (
        <p className="kr-warn">この列車は別の路線です。路線を切り替えて編集してください。</p>
      ) : null}
      {sameLine && !orderOk && st.length >= 2 ? (
        <p className="kr-warn">始発駅と終着駅の順が向きと合いません（上りは終点側から）。</p>
      ) : null}
      {!dwellOk ? (
        <p className="kr-warn">停車時間は 0〜86400 の整数（秒）にしてください。</p>
      ) : null}
      {middle.length > 0 ? (
        <table className="kr-table" aria-label="途中駅">
          <thead>
            <tr>
              <th>途中駅</th>
              <th>扱い</th>
              <th>番線</th>
              <th>停車 秒</th>
            </tr>
          </thead>
          <tbody>
            {middle.map((s) => {
              const x = stops[s.id];
              return (
                <tr key={s.id}>
                  <td>{s.name}</td>
                  <td>
                    <select
                      aria-label={`${s.name} の扱い`}
                      value={x?.kind ?? kindDefault}
                      onChange={(e) => setStop(s.id, { kind: e.target.value as StopState["kind"] })}
                    >
                      <option value="stop">停車</option>
                      <option value="pass">通過</option>
                      <option value="opstop">運転停車</option>
                    </select>
                  </td>
                  <td>
                    <select
                      aria-label={`${s.name} の番線`}
                      value={x?.track ?? ""}
                      onChange={(e) =>
                        setStop(s.id, {
                          kind: x?.kind ?? kindDefault,
                          track: e.target.value === "" ? null : Number(e.target.value),
                        })
                      }
                    >
                      <option value="">（本線）</option>
                      {s.tracks.map(([id, label]) => (
                        <option key={id} value={id}>
                          {label}
                        </option>
                      ))}
                    </select>
                  </td>
                  <td>
                    <input
                      aria-label={`${s.name} の停車時間`}
                      placeholder="30"
                      value={x?.dwell ?? ""}
                      onChange={(e) =>
                        setStop(s.id, { kind: x?.kind ?? kindDefault, dwell: e.target.value })
                      }
                    />
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      ) : null}
      <div className="kr-row">
        <button type="button" disabled={!ok || p.busy} onClick={save}>
          {t ? "列車を保存" : "列車を作る"}
        </button>
        {p.onCancel ? (
          <button type="button" onClick={p.onCancel}>
            閉じる
          </button>
        ) : null}
      </div>
      <p className="kr-small">
        時刻は走行計算の基準運転時分に余裕時分を足し、15 秒単位で切り上げて決まります。
      </p>
    </div>
  );
}

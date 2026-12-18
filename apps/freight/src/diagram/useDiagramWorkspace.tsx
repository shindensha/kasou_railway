// ダイヤモード（M5）：運行図表（中央）、列車の一覧と作成・変更（右）、競合の一覧（下ドック）。
// 競合は保存のたびに検出し、図表に赤い帯と×、一覧に種類・場所・時刻を出す（T-502 の警告表示）。
// trace: T-405, T-502, T-401, T-402
import { useCallback, useEffect, useState } from "react";
import { formatApiError, toast, type ApiError } from "@kasou/ui-core";
import { api, type DiagramView, type TrainInput } from "../ipc";
import { DiagramCanvas } from "./DiagramCanvas";
import { fitWindow, fmtTime, MINUTE } from "./draw";
import { TrainForm } from "./TrainForm";

const EMPTY: DiagramView = {
  lines: [],
  line_id: null,
  stations: [],
  kinds: [],
  consists: [],
  trains: [],
  marks: [],
  conflicts: [],
  warnings: [],
};

export function TrainList(p: {
  view: DiagramView;
  selected: number | null;
  onSelect: (id: number) => void;
}) {
  const trains = p.view.trains;
  if (trains.length === 0) return <p className="kr-muted">列車がありません。</p>;
  return (
    <table className="kr-table" aria-label="列車の一覧">
      <thead>
        <tr>
          <th>列車</th>
          <th>種別</th>
          <th>区間</th>
          <th>発</th>
        </tr>
      </thead>
      <tbody>
        {trains.map((t) => (
          <tr key={t.id} className={t.id === p.selected ? "is-selected" : ""}>
            <td>
              <button type="button" className="kr-link" onClick={() => p.onSelect(t.id)}>
                {t.number}
              </button>
            </td>
            <td style={{ color: t.color }}>{t.kind_name}</td>
            <td>
              {t.stops[0]?.station_name}→{t.stops[t.stops.length - 1]?.station_name}
            </td>
            <td>{fmtTime(t.stops[0]?.dep)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function ConflictList(p: {
  view: DiagramView;
  onPick: (trainId: number, t: number) => void;
}) {
  const v = p.view;
  return (
    <section aria-label="競合の一覧" className="kr-track">
      <h2>
        競合（{v.conflicts.length}）・交換 {v.marks.filter((m) => m.kind === "cross").length}
        ・追越し {v.marks.filter((m) => m.kind === "overtake").length}
      </h2>
      {v.conflicts.length === 0 ? (
        <p className="kr-ok">競合はありません。</p>
      ) : (
        <table className="kr-table">
          <thead>
            <tr>
              <th>種類</th>
              <th>列車</th>
              <th>場所</th>
              <th>時刻</th>
              <th>重なり</th>
            </tr>
          </thead>
          <tbody>
            {v.conflicts.map((c, i) => (
              <tr key={i}>
                <td className="kr-error">{c.label}</td>
                <td>
                  <button
                    type="button"
                    className="kr-link"
                    onClick={() => p.onPick(c.trains[1], c.start)}
                  >
                    {c.numbers[0]} × {c.numbers[1]}
                  </button>
                </td>
                <td>{c.place}</td>
                <td>
                  {fmtTime(c.start, true)}〜{fmtTime(c.end, true)}
                </td>
                <td>{Math.round(c.overlap_ms / 1000)} 秒</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {v.warnings.map((w, i) => (
        <p key={i} className="kr-warn">
          {w}
        </p>
      ))}
    </section>
  );
}

export function useDiagramWorkspace(active: boolean, hasProject: boolean) {
  const [view, setView] = useState<DiagramView>(EMPTY);
  const [lineId, setLineId] = useState<number | null>(null);
  const [selected, setSelected] = useState<number | null>(null);
  const [creating, setCreating] = useState(false);
  const [busy, setBusy] = useState(false);
  const [win, setWin] = useState<[number, number] | null>(null);
  const [tick, setTick] = useState(0);
  const refresh = useCallback(() => setTick((x) => x + 1), []);

  useEffect(() => {
    if (!active || !hasProject) {
      if (!hasProject) {
        setView(EMPTY);
        setLineId(null);
        setSelected(null);
        setCreating(false);
        setWin(null);
      }
      return;
    }
    let alive = true;
    api.diagramView(lineId).then(
      (v) => {
        if (!alive) return;
        setView(v);
        setWin((w) => w ?? fitWindow(v));
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, hasProject, lineId, tick]);

  const fire = (f: () => Promise<DiagramView>, ok: string) => {
    setBusy(true);
    f().then(
      (v) => {
        setView(v);
        setBusy(false);
        toast.success(ok);
      },
      (e: ApiError) => {
        setBusy(false);
        toast.error(formatApiError(e));
      },
    );
  };

  const train = view.trains.find((t) => t.id === selected) ?? null;
  const vl = view.line_id;
  const selectTrain = (id: number) => {
    setSelected(id);
    setCreating(false);
    const target = view.trains.find((t) => t.id === id);
    if (
      target &&
      target.line_id !== vl &&
      view.lines.some((l) => l.id === target.line_id)
    ) {
      setLineId(target.line_id);
      setWin(null);
    }
  };
  const save = (t: TrainInput) =>
    fire(
      async () => {
        const v = await api.trainSave({ view_line: vl, train: t });
        setCreating(false);
        if (t.id == null) {
          const made = v.trains.find((x) => x.number === t.number);
          if (made) setSelected(made.id);
          setWin(fitWindow(v));
        }
        return v;
      },
      t.id == null ? `列車 ${t.number} を作りました` : `列車 ${t.number} を保存しました`,
    );

  const right = !hasProject ? (
    <p className="kr-muted">プロジェクトを開くと、ダイヤを作れます。</p>
  ) : (
    <section className="kr-track" aria-label="ダイヤ">
      <label>
        路線
        <select
          aria-label="路線"
          value={vl ?? ""}
          onChange={(e) => {
            setLineId(Number(e.target.value));
            setWin(null);
          }}
        >
          {view.lines.map((l) => (
            <option key={l.id} value={l.id}>
              {l.name}
            </option>
          ))}
        </select>
      </label>
      {view.lines.length === 0 ? (
        <p className="kr-muted">路線がありません。「線路」で線路を確定してください。</p>
      ) : view.stations.length < 2 ? (
        <p className="kr-muted">
          この路線には駅が2つ以上必要です。「貨物駅」で駅を置いてください。
        </p>
      ) : null}
      <div className="kr-row">
        <button
          type="button"
          disabled={view.stations.length < 2}
          onClick={() => {
            setCreating(true);
            setSelected(null);
          }}
        >
          新しい列車
        </button>
        <button
          type="button"
          disabled={!view.trains.some((t) => t.on_line)}
          onClick={() => setWin(fitWindow(view))}
        >
          全体を表示
        </button>
      </div>
      {creating ? (
        <TrainForm
          key="new"
          view={view}
          train={null}
          busy={busy}
          onSave={save}
          onCancel={() => setCreating(false)}
        />
      ) : null}
      {train ? (
        <>
          <h2>列車 {train.number}</h2>
          <table className="kr-table" aria-label={`列車 ${train.number} の時刻`}>
            <thead>
              <tr>
                <th>駅</th>
                <th>着</th>
                <th>発</th>
              </tr>
            </thead>
            <tbody>
              {train.stops.map((s, i) => (
                <tr key={i}>
                  <td>{s.station_name}</td>
                  <td>{s.kind === "pass" ? "ﾚ" : fmtTime(s.arr, true)}</td>
                  <td>
                    {fmtTime(s.dep, true)}
                    {s.kind === "opstop" ? " ‖" : ""}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <div className="kr-row">
            {[-60, 60].map((d) => (
              <button
                key={d}
                type="button"
                disabled={busy}
                onClick={() =>
                  fire(
                    () => api.trainsShift({ view_line: vl, ids: [train.id], delta_ms: d * 1000 }),
                    `列車 ${train.number} を ${d > 0 ? "1 分繰り下げ" : "1 分繰り上げ"}ました`,
                  )
                }
              >
                {d > 0 ? "1分繰り下げ" : "1分繰り上げ"}
              </button>
            ))}
            <button
              type="button"
              disabled={busy}
              onClick={() =>
                fire(async () => {
                  const v = await api.trainsDelete({ view_line: vl, ids: [train.id] });
                  setSelected(null);
                  return v;
                }, `列車 ${train.number} を消しました`)
              }
            >
              列車を消す
            </button>
          </div>
          <TrainForm
            key={JSON.stringify([
              train.id,
              train.number,
              train.kind_id,
              train.consist_id,
              train.line_id,
              train.reverse,
              train.margin_rate,
              train.stops,
            ])}
            view={view}
            train={train}
            busy={busy}
            onSave={save}
          />
        </>
      ) : null}
      <h2>列車（{view.trains.length}）</h2>
      <TrainList view={view} selected={selected} onSelect={selectTrain} />
    </section>
  );

  const center =
    hasProject && view.stations.length >= 2 ? (
      <DiagramCanvas
        view={view}
        window={win ?? fitWindow(view)}
        onWindow={setWin}
        selected={selected}
        onSelect={(id) => {
          setSelected(id);
          if (id != null) setCreating(false);
        }}
      />
    ) : (
      <div className="placeholder">
        <div>
          <strong>ダイヤ</strong>
          <p>
            {hasProject
              ? "駅が2つ以上ある路線を選ぶと、運行図表を表示します。"
              : "プロジェクトを開いてください。"}
          </p>
        </div>
      </div>
    );

  const dock = hasProject ? (
    <ConflictList
      view={view}
      onPick={(id, t) => {
        setSelected(id);
        setCreating(false);
        const target = view.trains.find((x) => x.id === id);
        if (
          target &&
          target.line_id !== vl &&
          view.lines.some((l) => l.id === target.line_id)
        ) {
          setLineId(target.line_id);
        }
        const span = win ? win[1] - win[0] : 60 * MINUTE;
        setWin([t - span / 2, t + span / 2]);
      }}
    />
  ) : null;

  return { right, center, dock, refresh };
}

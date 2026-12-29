// ダイヤモード（M5）：運行図表（中央）、列車の一覧と作成・変更（右）、下ドックに競合の一覧と時刻表。
// 競合は保存のたびに検出し、図表に赤い帯と×、一覧に種類・場所・時刻を出す（T-502 の警告表示）。
// 時刻表（T-404）はキーボードだけで時刻・扱い・列車番号・種別・列車名を直せる。図表とは同じ
// データを見るので、セルを直すと図表も描き直す。図表ではスジのドラッグで平行移動・停車時間の
// 変更（T-406）、ダブルクリックで時刻表を開く。
// 図表と時刻表の同期（T-407）：どちらの編集も結果のデータ1つを両方が描く。選んだ列車も両方で合わせる。
// 自動調整の結果は変更案として下ドックで比べ、採用したときにはじめてダイヤが変わる（T-508）。
// trace: T-405, T-502, T-401, T-402, T-404, T-406, T-407, T-508
import { memo, useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { formatApiError, toast, type ApiError } from "@kasou/ui-core";
import {
  api,
  type AdjustRelax,
  type AdjustReport,
  type AdjustSettings,
  type CellEdit,
  type DiagramView,
  type Proposal,
  type TrainInput,
  type TrainView,
} from "../ipc";
import { DiagramCanvas } from "./DiagramCanvas";
import { fitWindow, fmtTime, MINUTE } from "./draw";
import { isStale, markSync, shareTrains, windowFor } from "./sync";
import { TimetableGrid } from "./TimetableGrid";
import { AdjustControls, AdjustRunning, AdjustSummary } from "./AdjustPanel";
import { mergeRelax, overlay, sameTrains } from "./proposal";
import { ProposalPanel } from "./ProposalPanel";
import { TrainForm } from "./TrainForm";
import { scrollFor, useScroll, visibleRange } from "./windowing";

/** この時間より長くかかる操作だけ「待ち」の表示にする [ms] */
const BUSY_DELAY_MS = 150;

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

/** 列車の一覧の1行の高さと、一覧の高さ [px] */
const ROW_H = 26;
const LIST_H = 364;

const TrainRow = memo(function TrainRow(p: {
  t: TrainView;
  selected: boolean;
  onSelect: RefObject<(id: number) => void>;
}) {
  const t = p.t;
  return (
    <tr className={p.selected ? "is-selected" : ""}>
      <td>
        <button type="button" className="kr-link" onClick={() => p.onSelect.current(t.id)}>
          {t.number}
        </button>
      </td>
      <td style={{ color: t.color }}>{t.kind_name}</td>
      <td>
        {t.stops[0]?.station_name}→{t.stops[t.stops.length - 1]?.station_name}
      </td>
      <td>{fmtTime(t.stops[0]?.dep)}</td>
    </tr>
  );
});

export function TrainList(p: {
  view: DiagramView;
  selected: number | null;
  onSelect: (id: number) => void;
}) {
  const onSelect = useRef(p.onSelect);
  onSelect.current = p.onSelect;
  const trains = p.view.trains;
  const box = useRef<HTMLDivElement>(null);
  const { scroll, onScroll, sync: syncScroll } = useScroll(ROW_H, "y");
  const at = trains.findIndex((t) => t.id === p.selected);
  // 図表・時刻表で選んだ列車の行へ
  useEffect(() => {
    const el = box.current;
    if (!el || at < 0) return;
    // 見出しの1行ぶん、見える高さは低い
    const top = scrollFor(at, ROW_H, el.scrollTop, el.clientHeight - ROW_H);
    if (top !== el.scrollTop) el.scrollTop = top;
    syncScroll(el.scrollTop);
  }, [at]);
  useEffect(() => {
    if (box.current) syncScroll(box.current.scrollTop);
    else syncScroll(0);
  }, [p.view.line_id, trains.length]);
  if (trains.length === 0) return <p className="kr-muted">列車がありません。</p>;
  const [from, to] = visibleRange(trains.length, ROW_H, scroll, LIST_H, 6, 40);
  const pad = (n: number) =>
    n > 0 ? (
      <tr aria-hidden="true" style={{ height: n * ROW_H }}>
        <td colSpan={4} />
      </tr>
    ) : null;
  return (
    <div
      ref={box}
      className="kr-trainlist"
      style={trains.length > 40 ? { maxHeight: LIST_H } : undefined}
      onScroll={onScroll}
    >
      <table className="kr-table" aria-label="列車の一覧" aria-rowcount={trains.length + 1}>
        <thead>
          <tr>
            <th>列車</th>
            <th>種別</th>
            <th>区間</th>
            <th>発</th>
          </tr>
        </thead>
        <tbody>
          {pad(from)}
          {trains.slice(from, to).map((t) => (
            <TrainRow key={t.id} t={t} selected={t.id === p.selected} onSelect={onSelect} />
          ))}
          {pad(trains.length - to)}
        </tbody>
      </table>
    </div>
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
  const [adjusting, setAdjusting] = useState(false);
  const adjustingRef = useRef(false);
  adjustingRef.current = adjusting;
  const projectOpenRef = useRef(hasProject);
  projectOpenRef.current = hasProject;
  /** 案ができなかったときの説明と、そのときに当てていた対策 */
  const [report, setReport] = useState<{ r: AdjustReport; relaxed: string[] } | null>(null);
  /** 最後に実行した自動調整の設定と対策（対策を足してもう一度計算するのに使う） */
  const lastRun = useRef<{ set: AdjustSettings; relax: AdjustRelax[] } | null>(null);
  /** 変更案と、案を作ったときの列車 */
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [baseTrains, setBaseTrains] = useState<TrainView[]>([]);
  const [current, setCurrent] = useState<number | null>(null);
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  const [compare, setCompare] = useState(true);
  const [dockTab, setDockTab] = useState<"conflicts" | "grid" | "proposals">("conflicts");
  const [reveal, setReveal] = useState<{ id: number; seq: number } | null>(null);
  const refresh = useCallback(() => setTick((x) => x + 1), []);
  /** 案の一覧を入れ替え、`id` の案を見る */
  const showProposals = (list: Proposal[], id: number | null) => {
    const c = list.find((x) => x.id === id) ?? list[0];
    setProposals(list);
    setCurrent(c?.id ?? null);
    setPicked(new Set(c?.trains.map((t) => t.id)));
    if (!c) setDockTab((t) => (t === "proposals" ? "conflicts" : t));
  };
  const clearResult = (dropServer = false) => {
    setReport(null);
    if (dropServer && proposals.length > 0) {
      void api.proposalReject(null).catch(() => undefined);
    }
    showProposals([], null);
  };
  const shown = useRef(view);
  /** 結果を待っている編集を送った時刻 */
  const sentAt = useRef<number | null>(null);
  const repliedAt = useRef(0);
  const lineRef = useRef(lineId);
  lineRef.current = lineId;
  /** 図表と時刻表が見るデータを入れ替える（古い結果は捨て、変わらない列車は使い回す。T-407） */
  const putView = useCallback((v: DiagramView): DiagramView => {
    if (isStale(shown.current, v)) {
      sentAt.current = null;
      return shown.current;
    }
    shown.current = shareTrains(shown.current, v);
    setView(shown.current);
    return shown.current;
  }, []);
  /** 編集の結果を入れる。待つ間に路線を変えていたら、その路線を読み直す */
  const putEdited = (v: DiagramView): DiagramView => {
    repliedAt.current = performance.now();
    if (lineRef.current != null && v.line_id !== lineRef.current) {
      sentAt.current = null;
      refresh();
      return shown.current;
    }
    return putView(v);
  };
  // 編集を送ってから、図表と時刻表の両方を描き終えるまでを測る（目標 100 ms、T-407）
  useEffect(() => {
    const t0 = sentAt.current;
    if (t0 == null) return;
    sentAt.current = null;
    const times = { start: t0, reply: repliedAt.current, drawn: performance.now() };
    requestAnimationFrame(() => setTimeout(() => markSync(times), 0));
  }, [view]);

  useEffect(() => {
    if (!active || !hasProject) {
      if (!hasProject) {
        if (adjustingRef.current) {
          void api.adjustStop(false).catch(() => undefined);
          setAdjusting(false);
        }
        shown.current = EMPTY;
        setView(EMPTY);
        setLineId(null);
        setSelected(null);
        setCreating(false);
        setWin(null);
        clearResult();
        setReveal(null);
      }
      return;
    }
    let alive = true;
    api.diagramView(lineId).then(
      (v) => {
        if (!alive) return;
        putView(v);
        setWin((w) => w ?? fitWindow(v));
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, hasProject, lineId, tick]);

  // 編集は1つずつ送る。すぐ終わる編集で画面を「待ち」に描き直さないよう、待ちの表示は遅らせる（T-407）
  const inFlight = useRef<ReturnType<typeof setTimeout> | null>(null);
  const begin = (): boolean => {
    if (inFlight.current != null) return false;
    inFlight.current = setTimeout(() => setBusy(true), BUSY_DELAY_MS);
    return true;
  };
  const finish = () => {
    if (inFlight.current != null) clearTimeout(inFlight.current);
    inFlight.current = null;
    setBusy(false);
  };
  useEffect(
    () => () => {
      if (inFlight.current != null) clearTimeout(inFlight.current);
    },
    [],
  );
  const fire = (f: () => Promise<DiagramView>, ok: string) => {
    if (!begin()) return;
    sentAt.current = performance.now();
    f().then(
      (v) => {
        finish();
        if (!projectOpenRef.current) {
          sentAt.current = null;
          return;
        }
        putEdited(v);
        toast.success(ok);
      },
      (e: ApiError) => {
        sentAt.current = null;
        finish();
        if (projectOpenRef.current) toast.error(formatApiError(e));
      },
    );
  };

  const train = view.trains.find((t) => t.id === selected) ?? null;
  const vl = view.line_id;
  /** 列車が図表の表示範囲の外なら、見える所へ動かす */
  const showTrain = (id: number) => {
    const t = shown.current.trains.find((x) => x.id === id);
    setWin((w) => windowFor(w ?? fitWindow(shown.current), t));
  };
  const editCell = (e: CellEdit): Promise<boolean> =>
    applyView(
      () => api.trainCellEdit({ view_line: vl, edit: e }),
      () => showTrain(e.train),
    );
  /** 編集の結果の図表を反映する。誤りは通知して false */
  const applyView = (req: () => Promise<DiagramView>, then?: () => void): Promise<boolean> => {
    if (!begin()) return Promise.resolve(false);
    sentAt.current = performance.now();
    return req().then(
      (v) => {
        finish();
        if (!projectOpenRef.current) {
          sentAt.current = null;
          return false;
        }
        putEdited(v);
        then?.();
        return true;
      },
      (err: ApiError) => {
        sentAt.current = null;
        finish();
        if (projectOpenRef.current) toast.error(formatApiError(err));
        return false;
      },
    );
  };
  const selectTrain = (id: number) => {
    setSelected(id);
    setCreating(false);
    const target = view.trains.find((t) => t.id === id);
    if (target && target.line_id !== vl && view.lines.some((l) => l.id === target.line_id)) {
      setLineId(target.line_id);
      setWin(null);
      clearResult(true);
      setReveal(null);
      return;
    }
    showTrain(id);
    if (dockTab === "grid") setReveal((r) => ({ id, seq: (r?.seq ?? 0) + 1 }));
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

  const cur = proposals.find((p) => p.id === current) ?? null;
  const stale = useMemo(
    () => proposals.length > 0 && !sameTrains(baseTrains, view.trains),
    [proposals, baseTrains, view.trains],
  );
  const shownOver = compare && !stale && !report && dockTab === "proposals" ? cur : null;
  const over = useMemo(
    () => (shownOver ? overlay(view, shownOver, picked) : null),
    [view, shownOver, picked],
  );

  /** 自動調整を計算し、変更案を並べる。ダイヤは変えない */
  const runAdjust = (set: AdjustSettings, relax: AdjustRelax[]) => {
    if (vl == null || !begin()) return;
    const base = shown.current.trains;
    lastRun.current = { set, relax };
    setAdjusting(true);
    setReport(null);
    api.trainsAdjust({ line_id: vl, relax, ...set }).then(
      (r) => {
        finish();
        setAdjusting(false);
        if (!projectOpenRef.current) return;
        // 待つ間に別の路線の列車を選んでいたら、その路線の図表のままにする
        if (lineRef.current != null && lineRef.current !== vl) return;
        if (r.proposals.length > 0) setBaseTrains(base);
        showProposals(r.proposals, r.pick ?? current);
        if (r.pick != null) {
          setDockTab("proposals");
          setCompare(true);
          toast.success(
            `変更案を ${r.proposals.length} 件並べました。採用するまでダイヤは変わりません`,
          );
          return;
        }
        setReport({ r: r.report, relaxed: r.relaxed });
        setDockTab((t) => (t === "proposals" ? "conflicts" : t));
        if (r.report.solved) {
          toast.info("自動調整で変える列車はありませんでした");
        } else if (r.report.stopped) {
          toast.info(r.report.reason ?? "自動調整をやめました");
        } else if (r.report.diagnosis) {
          toast.warn("自動調整できません。原因と対策の候補を下に出しました");
        } else {
          toast.error(`自動調整できません：${r.report.reason ?? ""}`);
        }
      },
      (e: ApiError) => {
        finish();
        setAdjusting(false);
        if (projectOpenRef.current) toast.error(formatApiError(e));
      },
    );
  };
  const accept = (p: Proposal, trains: number[] | null) => {
    if (!begin()) return;
    api.proposalAccept({ id: p.id, trains }).then(
      (v) => {
        finish();
        if (!projectOpenRef.current) return;
        putEdited(v);
        clearResult();
        const n = trains?.length ?? p.trains.length;
        const rest =
          v.conflicts.length > 0
            ? `競合が ${v.conflicts.length} 件残っています`
            : "競合はありません";
        toast.success(`変更案を採用し、列車 ${n} 本を変えました。${rest}`);
      },
      (e: ApiError) => {
        finish();
        if (projectOpenRef.current) toast.error(formatApiError(e));
      },
    );
  };
  const reject = (id: number | null) => {
    if (!begin()) return;
    api.proposalReject(id).then(
      (list) => {
        finish();
        if (!projectOpenRef.current) return;
        showProposals(list, current);
        toast.info("変更案を却下しました。ダイヤは変えていません");
      },
      (e: ApiError) => {
        finish();
        if (projectOpenRef.current) toast.error(formatApiError(e));
      },
    );
  };

  const right = !hasProject ? (
    <p className="kr-muted">プロジェクトを開くと、ダイヤを作れます。</p>
  ) : (
    <section className="kr-track" aria-label="ダイヤ">
      <label>
        路線
        <select
          aria-label="路線"
          disabled={adjusting}
          value={vl ?? ""}
          onChange={(e) => {
            setLineId(Number(e.target.value));
            setWin(null);
            clearResult(true);
            setReveal(null);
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
          disabled={adjusting || view.stations.length < 2}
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
      <AdjustControls
        disabled={
          busy ||
          adjusting ||
          vl == null ||
          view.conflicts.length === 0 ||
          view.trains.filter((t) => t.on_line).length < 2
        }
        onRun={(set) => runAdjust(set, [])}
      />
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
              train.no_auto,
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
        view={over?.view ?? view}
        ghosts={over?.ghosts}
        window={win ?? fitWindow(view)}
        onWindow={setWin}
        selected={selected}
        busy={busy}
        onSelect={(id) => {
          setSelected(id);
          if (id == null) return;
          setCreating(false);
          // 開いている時刻表も、その列車の向き（上り・下り）に合わせる
          if (dockTab === "grid") setReveal((r) => ({ id, seq: (r?.seq ?? 0) + 1 }));
        }}
        // 変更案を重ねている間は、スジをつかめない（今のダイヤの編集と紛れるため）
        onShift={
          over
            ? undefined
            : (train, dt) =>
                applyView(() => api.trainsShift({ view_line: vl, ids: [train], delta_ms: dt }))
        }
        onDragStop={
          over
            ? undefined
            : (train, station, dep) =>
                applyView(() => api.trainDragStop({ view_line: vl, train, station, dep_ms: dep }))
        }
        onOpen={(id) => {
          setSelected(id);
          setCreating(false);
          setDockTab("grid");
          setReveal((r) => ({ id, seq: (r?.seq ?? 0) + 1 }));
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

  /** 列車を選び、時刻 `t` の辺りを図表に出す（競合の一覧・解けない競合の説明から） */
  const pickAt = (id: number, t: number) => {
    setSelected(id);
    setCreating(false);
    const target = view.trains.find((x) => x.id === id);
    if (target && target.line_id !== vl && view.lines.some((l) => l.id === target.line_id)) {
      setLineId(target.line_id);
      clearResult(true);
      setReveal(null);
    } else if (dockTab === "grid") {
      setReveal((r) => ({ id, seq: (r?.seq ?? 0) + 1 }));
    }
    const span = win ? win[1] - win[0] : 60 * MINUTE;
    setWin([t - span / 2, t + span / 2]);
  };

  const dock = hasProject ? (
    <>
      {adjusting ? <AdjustRunning /> : null}
      {report ? (
        <AdjustSummary
          report={report.r}
          relaxed={report.relaxed}
          busy={busy || adjusting}
          onFix={(more) => {
            const last = lastRun.current;
            if (last) runAdjust(last.set, mergeRelax(last.relax, more));
          }}
          onClose={() => setReport(null)}
          onPick={(id, t) => (t == null ? selectTrain(id) : pickAt(id, t))}
        />
      ) : null}
      <div className="kr-seg" role="tablist" aria-label="下ドックの表示">
        {(
          [
            ["conflicts", `競合（${view.conflicts.length}）`],
            ["grid", "時刻表"],
            ...(cur ? [["proposals", `変更案（${proposals.length}）`] as const] : []),
          ] as const
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={dockTab === id}
            className={dockTab === id ? "is-active" : ""}
            onClick={() => {
              setReveal(null);
              setDockTab(id);
            }}
          >
            {label}
          </button>
        ))}
      </div>
      {dockTab === "grid" ? (
        <TimetableGrid
          view={view}
          selected={selected}
          busy={busy}
          reveal={reveal}
          onSelect={(id) => {
            setSelected(id);
            setCreating(false);
            showTrain(id);
          }}
          onEdit={editCell}
        />
      ) : dockTab === "proposals" && cur ? (
        <ProposalPanel
          view={view}
          proposals={proposals}
          current={cur}
          picked={picked}
          compare={compare}
          stale={stale}
          busy={busy || adjusting}
          onCurrent={(id) => showProposals(proposals, id)}
          onPicked={setPicked}
          onCompare={setCompare}
          onAccept={(ids) => accept(cur, ids)}
          onReject={reject}
          onTrain={selectTrain}
        />
      ) : (
        <ConflictList view={view} onPick={pickAt} />
      )}
    </>
  ) : null;

  return { right, center, dock, refresh };
}

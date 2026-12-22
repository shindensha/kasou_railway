// 時刻表グリッド（T-404、09 §6.1）：列（列車）× 行（列車番号・種別・列車名と、路線の駅）。
// キーボードだけで時刻を入れ・直せる：
// - 矢印でセルを移る。Enter か F2 で編集、文字を打つとそのまま編集を始める
// - 編集中は Enter で確定、Tab で確定して次の駅（Shift+Tab で前の駅）、Esc で取り消し
// - Delete・Backspace は時刻の固定を外す（計算に戻す）
// - 時刻は 10:05・1005・100530・10.05、+2 で2分後・-1 で1分前、ﾚ（または -）で通過、‖（または =）で
//   運転停車、○ で停車（固定を外す）
// 途中駅の時刻を入れると発車の時刻を固定し（停車を延ばす）、終着駅は到着を固定する。固定は太字。
// 列車が多くても速く描き直せるよう、見えている列だけを描き、セルは中身（列車・選択・編集）が
// 変わったものだけを描き直す（T-407）。
// trace: T-404, T-407
import { memo, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { flushSync } from "react-dom";
import type { CellEdit, DiagramView, StopView, TrainView } from "../ipc";
import { fmtTime } from "./draw";
import { scrollFor, slots, useScroll, visibleRange } from "./windowing";

const HEAD = ["列車番号", "種別", "列車名"] as const;
/** 見出しの列と、列車1本の列の幅 [px] */
const HEAD_W = 96;
const COL_W = 76;

type Dir = "down" | "up";

function stopText(s: StopView | undefined, last: boolean): string {
  if (!s) return "";
  if (s.kind === "pass") return "ﾚ";
  const t = fmtTime(last ? s.arr : (s.dep ?? s.arr), false);
  return s.kind === "opstop" ? `‖${t}` : t;
}

/** 編集を始めるときの文字（打ち直しやすい形） */
function editText(s: StopView | undefined, last: boolean): string {
  if (!s) return "";
  if (s.kind === "pass") return "ﾚ";
  return fmtTime(last ? s.arr : (s.dep ?? s.arr), true);
}

/** 列車 `t` のその行の停車（駅の行でなければ stop なし）。 */
function stopAt(t: TrainView, station: number | null) {
  if (station == null) return { stop: undefined, last: false };
  const i = t.stops.findIndex((s) => s.station === station);
  return { stop: t.stops[i], last: i === t.stops.length - 1 };
}

/** 編集を始めるときの文字。直せないセルは null */
function startOf(row: number, t: TrainView, station: number | null): string | null {
  if (row === 0) return t.number;
  if (row === 1) return t.kind_name;
  if (row === 2) return t.name ?? "";
  const x = stopAt(t, station);
  return x.stop ? editText(x.stop, x.last) : null;
}

type Handlers = {
  locked: () => boolean;
  click: (row: number, t: TrainView) => void;
  open: (row: number, t: TrainView) => void;
  change: (text: string) => void;
  commit: (then: number) => void;
  cancel: () => void;
};

const Cell = memo(function Cell(p: {
  t: TrainView;
  row: number;
  station: number | null;
  rowName: string;
  active: boolean;
  selected: boolean;
  /** このセルを編集中ならその文字 */
  editing: string | null;
  on: RefObject<Handlers>;
}) {
  const { t, row, active, editing } = p;
  const x = stopAt(t, p.station);
  const text =
    row === 0
      ? t.number
      : row === 1
        ? t.kind_name
        : row === 2
          ? (t.name ?? "")
          : stopText(x.stop, x.last);
  const arr = x.stop && x.stop.kind !== "pass" && !x.last ? x.stop.arr : null;
  const label = `${t.number} ${p.rowName}`;
  return (
    <td
      role="gridcell"
      aria-label={label}
      title={row === 2 && t.name ? t.name : undefined}
      tabIndex={active ? 0 : -1}
      data-active={active ? "true" : undefined}
      data-testid={`tt-${t.number}-${row}`}
      aria-readonly={startOf(row, t, p.station) == null ? true : undefined}
      className={
        (row === 1 || row === 2 ? "is-name " : "") +
        (active ? "is-active " : "") +
        (p.selected ? "is-selected " : "") +
        (x.stop?.pinned ? "is-pinned " : "") +
        (p.station != null && !x.stop ? "is-off" : "")
      }
      onClick={() => p.on.current.click(row, t)}
      onDoubleClick={() => p.on.current.open(row, t)}
    >
      {editing != null ? (
        <input
          autoFocus
          aria-label={`${label} を編集`}
          value={editing}
          onChange={(e) => p.on.current.change(e.target.value)}
          onFocus={(e) => e.target.setSelectionRange(9999, 9999)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (p.on.current.locked()) {
              e.preventDefault();
              e.stopPropagation();
              return;
            }
            if (e.key === "Enter") {
              e.preventDefault();
              p.on.current.commit(0);
            } else if (e.key === "Tab") {
              e.preventDefault();
              p.on.current.commit(e.shiftKey ? -1 : 1);
            } else if (e.key === "Escape") {
              e.preventDefault();
              p.on.current.cancel();
            }
            e.stopPropagation();
          }}
        />
      ) : (
        <>
          {arr != null && arr !== x.stop?.dep ? (
            <span className="kr-tt-arr">{fmtTime(arr, false)}着</span>
          ) : null}
          {text}
        </>
      )}
    </td>
  );
});

export function TimetableGrid(p: {
  view: DiagramView;
  selected: number | null;
  busy: boolean;
  onSelect: (id: number) => void;
  /** 図表のダブルクリックで開く列車（seq が変わるたびに、その列車の向きを出す） */
  reveal?: { id: number; seq: number } | null;
  /** 成功すれば true */
  onEdit: (e: CellEdit) => Promise<boolean>;
}) {
  const v = p.view;
  const revealDir = (r: { id: number; seq: number } | null | undefined): Dir | null => {
    const t = r ? v.trains.find((x) => x.id === r.id) : undefined;
    if (t && t.on_line && t.line_id === v.line_id) return t.down ? "down" : "up";
    return null;
  };
  const [dir, setDir] = useState<Dir>(() => revealDir(p.reveal) ?? "down");
  const stations = useMemo(
    () => (dir === "down" ? v.stations : v.stations.slice().reverse()),
    [v.stations, dir],
  );
  const trains = useMemo(
    () =>
      v.trains
        .filter((t) => t.on_line && t.line_id === v.line_id && t.down === (dir === "down"))
        .sort(
          (a, b) =>
            (a.stops[0]?.dep ?? 0) - (b.stops[0]?.dep ?? 0) || a.number.localeCompare(b.number),
        ),
    [v.trains, v.line_id, dir],
  );
  const rows = HEAD.length + stations.length;
  const [cur, setCur] = useState<[number, number]>([HEAD.length, 0]);
  const [editing, setEditingState] = useState<string | null>(null);
  // 打鍵は描画より速く届くことがあるので、いまの編集中の文字は ref でも持つ
  const editRef = useRef<string | null>(null);
  const committingRef = useRef(false);
  const locked = () => p.busy || committingRef.current;
  const setEditing = (v: string | null | ((x: string | null) => string | null)) => {
    const nv = typeof v === "function" ? v(editRef.current) : v;
    editRef.current = nv;
    setEditingState(nv);
  };
  /** 編集を始める：入力をすぐに出してフォーカスを移し、続けて打った文字が入力に入るようにする */
  const beginEdit = (text: string) => {
    flushSync(() => setEditing(text));
    const el = table.current?.querySelector<HTMLInputElement>('[data-active="true"] input');
    if (el) {
      el.focus();
      el.setSelectionRange(text.length, text.length);
    }
  };
  const table = useRef<HTMLTableElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const wantFocus = useRef(false);
  const { scroll, onScroll, sync: syncScroll } = useScroll(COL_W, "x");
  const [r, c] = [Math.min(cur[0], rows - 1), Math.min(cur[1], Math.max(trains.length - 1, 0))];
  const train: TrainView | undefined = trains[c];

  // 路線が変わったら編集状態を閉じる
  useEffect(() => {
    setEditing(null);
    setCur([HEAD.length, 0]);
    if (box.current) box.current.scrollLeft = 0;
    syncScroll(0);
  }, [v.line_id]);

  // 図表のダブルクリックで開いた列車が逆向きなら、向きを切り替える
  useEffect(() => {
    const next = revealDir(p.reveal);
    if (next && next !== dir) {
      setDir(next);
      setEditing(null);
      if (box.current) box.current.scrollLeft = 0;
      syncScroll(0);
    }
  }, [p.reveal?.seq]);
  // 図表・一覧で選んだ列車の列へ（列順入れ替え後もフォーカスを追従させる）
  const selectedIdx = useMemo(
    () => (p.selected == null ? -1 : trains.findIndex((t) => t.id === p.selected)),
    [p.selected, trains],
  );
  useEffect(() => {
    if (selectedIdx >= 0 && selectedIdx !== c) {
      if (table.current?.contains(document.activeElement)) wantFocus.current = true;
      setEditing(null);
      setCur(([rr]) => [rr, selectedIdx]);
    }
  }, [selectedIdx, c]);

  // 編集を終えたら、選んでいるセルにフォーカスを戻す（描画のあとで）
  const [, setTick] = useState(0);
  const focusCell = () => {
    wantFocus.current = true;
    setTick((x) => x + 1);
  };
  useEffect(() => {
    // 選択列車の列追従が完了する前の過渡レンダーではフォーカスを消費しない
    if (!wantFocus.current || editing != null || (selectedIdx >= 0 && selectedIdx !== c)) return;
    const el = table.current?.querySelector<HTMLElement>('[data-active="true"]');
    if (el) {
      el.focus();
      wantFocus.current = false;
    }
  });

  const stationOf = (row: number) => stations[row - HEAD.length]?.id ?? null;
  const startText = (row: number, t: TrainView | undefined): string | null =>
    t ? startOf(row, t, stationOf(row)) : null;
  const makeEdit = (row: number, t: TrainView, value: string): CellEdit | null => {
    if (row === 0) return { field: "number", train: t.id, value };
    if (row === 1) return { field: "kind", train: t.id, value };
    if (row === 2) return { field: "name", train: t.id, value };
    const station = stationOf(row);
    return station != null && stopAt(t, station).stop
      ? { field: "stop", train: t.id, station, value }
      : null;
  };

  const move = (dr: number, dc: number) => {
    if (dc === 0) {
      setCur(([rr, cc]) => [Math.max(0, Math.min(rows - 1, rr + dr)), cc]);
      focusCell();
      return;
    }
    const nr = Math.max(0, Math.min(rows - 1, r + dr));
    const nc = Math.max(0, Math.min(trains.length - 1, c + dc));
    setCur([nr, nc]);
    focusCell();
    if (trains[nc] && (nc !== c || trains[nc]!.id !== p.selected)) p.onSelect(trains[nc]!.id);
  };

  const commit = async (value: string, then: number) => {
    if (locked()) return;
    if (!train) {
      setEditing(null);
      focusCell();
      return;
    }
    const e = makeEdit(r, train, value);
    if (e && value !== startText(r, train)) {
      if (train.id !== p.selected) p.onSelect(train.id);
      committingRef.current = true;
      let ok = false;
      try {
        ok = await p.onEdit(e);
      } finally {
        committingRef.current = false;
      }
      if (!ok) {
        // 誤りなら打った値のまま編集を続ける
        if (editRef.current == null) beginEdit(value);
        else setEditing(value);
        return;
      }
    }
    setEditing(null);
    if (then) move(then, 0);
    focusCell();
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (locked()) {
      e.preventDefault();
      return;
    }
    const k = e.key;
    const cur = editRef.current;
    if (cur != null) {
      // 編集の入力にフォーカスが移る前に届いた打鍵を落とさない（速く打ったとき）
      if ((e.target as HTMLElement).tagName === "INPUT") return;
      if (k.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
        setEditing((x) => (x ?? "") + k);
      } else if (k === "Backspace") {
        setEditing((x) => (x ?? "").slice(0, -1));
      } else if (k === "Enter" || k === "Tab") {
        void commit(cur, k === "Tab" ? (e.shiftKey ? -1 : 1) : 0);
      } else if (k === "Escape") {
        setEditing(null);
        focusCell();
      } else return;
      e.preventDefault();
      return;
    }
    if (!train) return;
    if (k === "ArrowDown") move(1, 0);
    else if (k === "ArrowUp") move(-1, 0);
    else if (k === "ArrowRight") move(0, 1);
    else if (k === "ArrowLeft") move(0, -1);
    else if (k === "Enter" || k === "F2") {
      const t = startText(r, train);
      if (t != null) beginEdit(t);
    } else if (k === "Delete" || k === "Backspace") {
      // 列車名のクリア、または時刻固定されている途中駅・終着駅の固定解除のみ行う
      const canClear =
        r === 2 || (r >= HEAD.length && Boolean(stopAt(train, stationOf(r)).stop?.pinned));
      if (canClear) void commit("", 0);
    } else if (k.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      if (startText(r, train) != null) beginEdit(k);
    } else return;
    e.preventDefault();
  };

  // セルから呼ぶ操作。いつも最新の状態を見るよう ref に入れ、セルの描き直しを起こさない
  const handlers = useRef<Handlers>(null!);
  handlers.current = {
    locked,
    click: (row, t) => {
      if (locked()) return;
      const j = trains.findIndex((x) => x.id === t.id);
      if (row !== r || j !== c) setEditing(null);
      setCur([row, j]);
      if (t.id !== p.selected) p.onSelect(t.id);
    },
    open: (row, t) => {
      if (locked()) return;
      const text = startText(row, t);
      if (text != null) beginEdit(text);
    },
    change: (text) => {
      if (!locked()) setEditing(text);
    },
    commit: (then) => void commit(editRef.current ?? "", then),
    cancel: () => {
      setEditing(null);
      focusCell();
    },
  };

  // 選んでいる列を見える所へ（図表で選んだ・動かしたとき。T-407）
  const [width, setWidth] = useState(1000);
  useEffect(() => {
    const el = box.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((es) => {
      const w = es[0]?.contentRect.width;
      if (w && w > 0) setWidth(Math.floor(w));
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [trains.length > 0]);
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    if (el.clientWidth > 0) setWidth(el.clientWidth);
    const x = scrollFor(c, COL_W, el.scrollLeft, el.clientWidth - HEAD_W);
    if (x !== el.scrollLeft) el.scrollLeft = x;
    syncScroll(el.scrollLeft);
  }, [train?.id, c]);
  // 列が多いときは、見えている列とカーソルの列だけを描く
  const cols = slots(trains.length, visibleRange(trains.length, COL_W, scroll, width, 3, 30), c);

  if (v.stations.length < 2) return null;
  return (
    <section aria-label="時刻表" className="kr-track kr-ttgrid">
      <div className="kr-row">
        <div className="kr-seg" role="tablist" aria-label="時刻表の向き">
          {(
            [
              ["down", "下り"],
              ["up", "上り"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={dir === id}
              className={dir === id ? "is-active" : ""}
              onClick={() => {
                if (locked()) return;
                setDir(id);
                setEditing(null);
                setCur([HEAD.length, 0]);
                if (box.current) box.current.scrollLeft = 0;
                syncScroll(0);
              }}
            >
              {label}
            </button>
          ))}
        </div>
        <span className="kr-small">
          矢印で移動・Enter で編集と確定・Tab で次の駅・Esc で取消・Delete で固定を外す。時刻は 1005
          や 10:05:30、+2、ﾚ（通過）、‖（運転停車）
        </span>
      </div>
      {trains.length === 0 ? (
        <p className="kr-muted">{dir === "down" ? "下り" : "上り"}の列車がありません。</p>
      ) : (
        <div ref={box} className="kr-ttgrid-scroll" onScroll={onScroll}>
          <table
            ref={table}
            role="grid"
            aria-label={`時刻表（${dir === "down" ? "下り" : "上り"}）`}
            aria-busy={p.busy}
            aria-colcount={trains.length + 1}
            style={{ width: HEAD_W + trains.length * COL_W }}
            onKeyDown={onKey}
          >
            <colgroup>
              <col style={{ width: HEAD_W }} />
              {cols.map((s) =>
                "gap" in s ? (
                  <col key={`g${s.at}`} style={{ width: s.gap * COL_W }} />
                ) : (
                  <col key={trains[s.index]!.id} style={{ width: COL_W }} />
                ),
              )}
            </colgroup>
            <thead>
              <tr>
                <th scope="col">駅</th>
                {cols.map((s) => {
                  if ("gap" in s) return <td key={`g${s.at}`} aria-hidden="true" />;
                  const t = trains[s.index]!;
                  return (
                    <th
                      key={t.id}
                      scope="col"
                      className={t.id === p.selected ? "is-selected" : ""}
                      style={{ color: t.color }}
                      aria-colindex={s.index + 2}
                    >
                      {t.number}
                    </th>
                  );
                })}
              </tr>
            </thead>
            <tbody>
              {Array.from({ length: rows }, (_, row) => {
                const st = row >= HEAD.length ? stations[row - HEAD.length]! : null;
                return (
                  <tr key={row} className={row === HEAD.length - 1 ? "is-headend" : ""}>
                    <th scope="row">{st ? st.name : HEAD[row]}</th>
                    {cols.map((s) => {
                      if ("gap" in s) return <td key={`g${s.at}`} aria-hidden="true" />;
                      const t = trains[s.index]!;
                      const active = row === r && s.index === c;
                      return (
                        <Cell
                          key={t.id}
                          t={t}
                          row={row}
                          station={st?.id ?? null}
                          rowName={st ? st.name : HEAD[row]!}
                          active={active}
                          selected={t.id === p.selected}
                          editing={active ? editing : null}
                          on={handlers}
                        />
                      );
                    })}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

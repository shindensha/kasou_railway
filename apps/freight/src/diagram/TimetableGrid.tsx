// 時刻表グリッド（T-404、09 §6.1）：列（列車）× 行（列車番号・種別・列車名と、路線の駅）。
// キーボードだけで時刻を入れ・直せる：
// - 矢印でセルを移る。Enter か F2 で編集、文字を打つとそのまま編集を始める
// - 編集中は Enter で確定、Tab で確定して次の駅（Shift+Tab で前の駅）、Esc で取り消し
// - Delete・Backspace は時刻の固定を外す（計算に戻す）
// - 時刻は 10:05・1005・100530・10.05、+2 で2分後・-1 で1分前、ﾚ（または -）で通過、‖（または =）で
//   運転停車、○ で停車（固定を外す）
// 途中駅の時刻を入れると発車の時刻を固定し（停車を延ばす）、終着駅は到着を固定する。固定は太字。
// trace: T-404
import { useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import type { CellEdit, DiagramView, StopView, TrainView } from "../ipc";
import { fmtTime } from "./draw";

const HEAD = ["列車番号", "種別", "列車名"] as const;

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
  const [r, c] = [Math.min(cur[0], rows - 1), Math.min(cur[1], Math.max(trains.length - 1, 0))];
  const train: TrainView | undefined = trains[c];

  // 路線が変わったら編集状態を閉じる
  useEffect(() => {
    setEditing(null);
    setCur([HEAD.length, 0]);
  }, [v.line_id]);

  // 図表のダブルクリックで開いた列車が逆向きなら、向きを切り替える
  useEffect(() => {
    const next = revealDir(p.reveal);
    if (next && next !== dir) {
      setDir(next);
      setEditing(null);
    }
  }, [p.reveal?.seq]);
  // 図表・一覧で選んだ列車の列へ
  useEffect(() => {
    const i = trains.findIndex((t) => t.id === p.selected);
    if (i >= 0 && i !== c) {
      setEditing(null);
      setCur(([rr]) => [rr, i]);
    }
  }, [p.selected, trains]);

  // 編集を終えたら、選んでいるセルにフォーカスを戻す（描画のあとで）
  const wantFocus = useRef(false);
  const [, setTick] = useState(0);
  const focusCell = () => {
    wantFocus.current = true;
    setTick((x) => x + 1);
  };
  useEffect(() => {
    if (!wantFocus.current || editing != null) return;
    const el = table.current?.querySelector<HTMLElement>('[data-active="true"]');
    if (el) {
      el.focus();
      wantFocus.current = false;
    }
  });

  const cellOf = (row: number, t: TrainView | undefined) => {
    if (!t) return { stop: undefined, last: false, station: null as number | null };
    if (row < HEAD.length) return { stop: undefined, last: false, station: null };
    const st = stations[row - HEAD.length]!;
    const i = t.stops.findIndex((s) => s.station === st.id);
    return { stop: t.stops[i], last: i === t.stops.length - 1, station: st.id };
  };
  const startText = (row: number, t: TrainView | undefined): string | null => {
    if (!t) return null;
    if (row === 0) return t.number;
    if (row === 1) return t.kind_name;
    if (row === 2) return t.name ?? "";
    const x = cellOf(row, t);
    return x.stop ? editText(x.stop, x.last) : null;
  };
  const makeEdit = (row: number, t: TrainView, value: string): CellEdit | null => {
    if (row === 0) return { field: "number", train: t.id, value };
    if (row === 1) return { field: "kind", train: t.id, value };
    if (row === 2) return { field: "name", train: t.id, value };
    const x = cellOf(row, t);
    return x.stop && x.station != null
      ? { field: "stop", train: t.id, station: x.station, value }
      : null;
  };

  const move = (dr: number, dc: number) => {
    if (dc === 0) {
      setCur(([rr, cc]) => [Math.max(0, Math.min(rows - 1, rr + dr)), cc]);
      return;
    }
    const nr = Math.max(0, Math.min(rows - 1, r + dr));
    const nc = Math.max(0, Math.min(trains.length - 1, c + dc));
    setCur([nr, nc]);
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
      const canClear = r === 2 || (r >= HEAD.length && Boolean(cellOf(r, train).stop?.pinned));
      if (canClear) void commit("", 0);
    } else if (k.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      if (startText(r, train) != null) beginEdit(k);
    } else return;
    e.preventDefault();
  };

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
        <div className="kr-ttgrid-scroll">
          <table
            ref={table}
            role="grid"
            aria-label={`時刻表（${dir === "down" ? "下り" : "上り"}）`}
            aria-busy={p.busy}
            onKeyDown={onKey}
          >
            <thead>
              <tr>
                <th scope="col">駅</th>
                {trains.map((t, j) => (
                  <th
                    key={t.id}
                    scope="col"
                    className={t.id === p.selected ? "is-selected" : ""}
                    style={{ color: t.color }}
                    aria-colindex={j + 2}
                  >
                    {t.number}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {Array.from({ length: rows }, (_, row) => {
                const st = row >= HEAD.length ? stations[row - HEAD.length]! : null;
                return (
                  <tr key={row} className={row === HEAD.length - 1 ? "is-headend" : ""}>
                    <th scope="row">{st ? st.name : HEAD[row]}</th>
                    {trains.map((t, j) => {
                      const active = row === r && j === c;
                      const x = cellOf(row, t);
                      const text =
                        row === 0
                          ? t.number
                          : row === 1
                            ? t.kind_name
                            : row === 2
                              ? (t.name ?? "")
                              : stopText(x.stop, x.last);
                      const arr =
                        x.stop && x.stop.kind !== "pass" && !x.last && x.stop.arr != null
                          ? x.stop.arr
                          : null;
                      const label = `${t.number} ${st ? st.name : HEAD[row]}`;
                      return (
                        <td
                          key={t.id}
                          role="gridcell"
                          aria-label={label}
                          tabIndex={active ? 0 : -1}
                          data-active={active ? "true" : undefined}
                          data-testid={`tt-${t.number}-${row}`}
                          aria-readonly={startText(row, t) == null ? true : undefined}
                          className={
                            (active ? "is-active " : "") +
                            (t.id === p.selected ? "is-selected " : "") +
                            (x.stop?.pinned ? "is-pinned " : "") +
                            (st && !x.stop ? "is-off" : "")
                          }
                          onClick={() => {
                            if (locked()) return;
                            if (row !== r || j !== c) setEditing(null);
                            setCur([row, j]);
                            if (t.id !== p.selected) p.onSelect(t.id);
                          }}
                          onDoubleClick={() => {
                            if (locked()) return;
                            const s = startText(row, t);
                            if (s != null) beginEdit(s);
                          }}
                        >
                          {active && editing != null ? (
                            <input
                              autoFocus
                              aria-label={`${label} を編集`}
                              value={editing}
                              onChange={(e) => {
                                if (!locked()) setEditing(e.target.value);
                              }}
                              onFocus={(e) => e.target.setSelectionRange(9999, 9999)}
                              onKeyDown={(e) => {
                                if (e.nativeEvent.isComposing || e.keyCode === 229) return;
                                if (locked()) {
                                  e.preventDefault();
                                  e.stopPropagation();
                                  return;
                                }
                                if (e.key === "Enter") {
                                  e.preventDefault();
                                  void commit(editRef.current ?? "", 0);
                                } else if (e.key === "Tab") {
                                  e.preventDefault();
                                  void commit(editRef.current ?? "", e.shiftKey ? -1 : 1);
                                } else if (e.key === "Escape") {
                                  e.preventDefault();
                                  setEditing(null);
                                  focusCell();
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

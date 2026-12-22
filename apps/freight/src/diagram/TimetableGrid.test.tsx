// trace: T-404
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CellEdit, DiagramView, StopView, TrainView } from "../ipc";
import { parseTime } from "./draw";
import { TimetableGrid } from "./TimetableGrid";

afterEach(cleanup);

const T = (s: string) => parseTime(s)!;

function stop(
  station: number,
  kind: StopView["kind"],
  arr: string | null,
  dep: string | null,
  pinned = false,
): StopView {
  return {
    station,
    station_name: `駅${station}`,
    kind,
    arr: arr == null ? null : T(arr),
    dep: dep == null ? null : T(dep),
    track: null,
    min_dwell_s: null,
    pinned,
    km: station,
  };
}

function train(id: number, number: string, down: boolean, stops: StopView[]): TrainView {
  return {
    id,
    number,
    kind_id: 3,
    kind_name: "専用貨物",
    color: "#2c3e50",
    line_style: "dashdot",
    name: id === 1 ? "石油" : null,
    consist_id: 1,
    line_id: 1,
    reverse: !down,
    margin_rate: 0.05,
    down,
    on_line: true,
    stops,
  };
}

const view: DiagramView = {
  lines: [{ id: 1, name: "本線" }],
  line_id: 1,
  stations: [
    { id: 0, name: "A駅", from_m: 0, to_m: 600, km: 0.3, tracks: [] },
    { id: 4, name: "B駅", from_m: 3700, to_m: 5300, km: 4.5, tracks: [] },
    { id: 8, name: "C駅", from_m: 8400, to_m: 9000, km: 8.7, tracks: [] },
  ],
  kinds: [],
  consists: [],
  trains: [
    // 後の発車を先に入れて、並べ替えを確かめる
    train(2, "8093", true, [
      stop(0, "origin", null, "11:00"),
      stop(4, "pass", null, "11:04:30"),
      stop(8, "terminus", "11:09", null),
    ]),
    train(1, "8091", true, [
      stop(0, "origin", null, "10:00"),
      stop(4, "stop", "10:04", "10:06", true),
      stop(8, "terminus", "10:11:30", null),
    ]),
    train(3, "8092", false, [stop(4, "origin", null, "12:00"), stop(0, "terminus", "12:05", null)]),
  ],
  marks: [],
  conflicts: [],
  warnings: [],
};

function grid(onEdit = vi.fn(async (_e: CellEdit) => true)) {
  const onSelect = vi.fn();
  render(
    <TimetableGrid view={view} selected={null} busy={false} onSelect={onSelect} onEdit={onEdit} />,
  );
  const g = screen.getByRole("grid");
  return { g, onEdit, onSelect };
}

const active = () => document.querySelector<HTMLElement>('[data-active="true"]')!;
const input = () => screen.getByRole("textbox") as HTMLInputElement;
const key = (el: Element, k: string, o: Partial<KeyboardEventInit> = {}) =>
  fireEvent.keyDown(el, { key: k, ...o });
const flush = () => act(async () => {});

describe("時刻表グリッド（T-404）", () => {
  it("下りの列車を発車順の列、駅を行に並べる", () => {
    grid();
    expect(screen.getByRole("grid", { name: "時刻表（下り）" })).toBeTruthy();
    const heads = screen.getAllByRole("columnheader").map((h) => h.textContent);
    expect(heads).toEqual(["駅", "8091", "8093"]);
    expect(screen.getByTestId("tt-8091-1").textContent).toBe("専用貨物");
    expect(screen.getByTestId("tt-8091-2").textContent).toBe("石油");
    expect(screen.getByTestId("tt-8091-3").textContent).toBe("10:00");
    // 停車駅は着と発、固定は太字
    const b = screen.getByTestId("tt-8091-4");
    expect(b.textContent).toBe("10:04着10:06");
    expect(b.className).toContain("is-pinned");
    expect(screen.getByTestId("tt-8093-4").textContent).toBe("ﾚ");
    expect(screen.getByTestId("tt-8091-5").textContent).toBe("10:11:30");
    // 上りに切り替える
    fireEvent.click(screen.getByRole("tab", { name: "上り" }));
    expect(screen.getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["駅", "8092"]);
    expect(screen.getAllByRole("rowheader").map((h) => h.textContent)).toEqual([
      "列車番号",
      "種別",
      "列車名",
      "C駅",
      "B駅",
      "A駅",
    ]);
  });

  it("キーボードだけで時刻を入れ、Tab で次の駅へ進む", async () => {
    const { g, onEdit, onSelect } = grid();
    // 最初は 8091 の始発駅
    expect(active().getAttribute("aria-label")).toBe("8091 A駅");
    // 打つとそのまま編集が始まる
    key(g, "1");
    fireEvent.change(input(), { target: { value: "1010" } });
    key(input(), "Tab");
    await flush();
    expect(onEdit).toHaveBeenLastCalledWith({
      field: "stop",
      train: 1,
      station: 0,
      value: "1010",
    });
    expect(active().getAttribute("aria-label")).toBe("8091 B駅");
    // F2 で今の時刻から直す。Enter で確定してその場に残る
    key(g, "F2");
    expect(input().value).toBe("10:06:00");
    fireEvent.change(input(), { target: { value: "+2" } });
    key(input(), "Enter");
    await flush();
    expect(onEdit).toHaveBeenLastCalledWith({
      field: "stop",
      train: 1,
      station: 4,
      value: "+2",
    });
    expect(active().getAttribute("aria-label")).toBe("8091 B駅");
    // 右へ移ると列車を選ぶ。通過は ﾚ で、- を打てば通過
    key(g, "ArrowRight");
    expect(onSelect).toHaveBeenLastCalledWith(2);
    expect(active().getAttribute("aria-label")).toBe("8093 B駅");
    key(g, "Enter");
    expect(input().value).toBe("ﾚ");
    fireEvent.change(input(), { target: { value: "11:05" } });
    key(input(), "Tab", { shiftKey: true });
    await flush();
    expect(onEdit).toHaveBeenLastCalledWith({
      field: "stop",
      train: 2,
      station: 4,
      value: "11:05",
    });
    expect(active().getAttribute("aria-label")).toBe("8093 A駅");
  });

  it("Esc で取り消し、Delete で固定を外し、変えなければ送らない", async () => {
    const { g, onEdit } = grid();
    key(g, "ArrowDown");
    key(g, "9");
    key(input(), "Escape");
    expect(screen.queryByRole("textbox")).toBeNull();
    key(g, "Enter");
    key(input(), "Enter");
    await flush();
    expect(onEdit).not.toHaveBeenCalled();
    key(g, "Delete");
    await flush();
    expect(onEdit).toHaveBeenLastCalledWith({ field: "stop", train: 1, station: 4, value: "" });
  });

  it("入力にフォーカスが移る前の打鍵も落とさない", async () => {
    const { g, onEdit } = grid();
    key(g, "1");
    // 入力が出る前に表に届いた打鍵（速く打ったとき）
    key(active(), "0");
    key(active(), "3");
    key(active(), "0");
    expect(input().value).toBe("1030");
    key(active(), "Enter");
    await flush();
    expect(onEdit).toHaveBeenLastCalledWith({
      field: "stop",
      train: 1,
      station: 0,
      value: "1030",
    });
  });

  it("誤りなら打った値のまま編集を続ける", async () => {
    const onEdit = vi.fn(async (_e: CellEdit) => false);
    const { g } = grid(onEdit);
    key(g, "x");
    key(input(), "Enter");
    await flush();
    expect(input().value).toBe("x");
  });

  it("列車番号・種別・列車名を直す", async () => {
    const { g, onEdit } = grid();
    key(g, "ArrowUp");
    key(g, "ArrowUp");
    key(g, "ArrowUp");
    expect(active().getAttribute("aria-label")).toBe("8091 列車番号");
    key(g, "Enter");
    fireEvent.change(input(), { target: { value: "9091" } });
    key(input(), "Tab");
    await flush();
    expect(onEdit).toHaveBeenLastCalledWith({ field: "number", train: 1, value: "9091" });
    expect(active().getAttribute("aria-label")).toBe("8091 種別");
    key(g, "Enter");
    fireEvent.change(input(), { target: { value: "普通" } });
    key(input(), "Tab");
    await flush();
    expect(onEdit).toHaveBeenLastCalledWith({ field: "kind", train: 1, value: "普通" });
    key(g, "Backspace");
    await flush();
    expect(onEdit).toHaveBeenLastCalledWith({ field: "name", train: 1, value: "" });
  });

  it("始発駅・未固定駅での Delete は送らず、別セルクリックで編集がワープせず先頭列も選択同期する", async () => {
    const { g, onEdit, onSelect } = grid();
    // 始発駅（8091 A駅）で Delete しても送らない
    key(g, "Delete");
    await flush();
    expect(onEdit).not.toHaveBeenCalled();
    // 先頭列をクリックしても selected !== 1 なので onSelect(1) が呼ばれる
    fireEvent.click(screen.getByTestId("tt-8091-3"));
    expect(onSelect).toHaveBeenLastCalledWith(1);
    // 編集中に別セルをクリックすると入力が閉じて別セルにワープしない
    key(g, "1");
    expect(input().value).toBe("1");
    fireEvent.click(screen.getByTestId("tt-8093-5"));
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(active().getAttribute("aria-label")).toBe("8093 C駅");
    expect(onSelect).toHaveBeenLastCalledWith(2);
    // 未固定の終着駅（8093 C駅）で Delete しても送らない
    key(g, "Delete");
    await flush();
    expect(onEdit).not.toHaveBeenCalled();
  });

  it("IME 変換中の Enter は確定せず、送信処理中の重複操作を無視する", async () => {
    let finish!: (ok: boolean) => void;
    const onEdit = vi.fn(
      (_e: CellEdit) =>
        new Promise<boolean>((resolve) => {
          finish = resolve;
        }),
    );
    const { g } = grid(onEdit);
    key(g, "1");
    fireEvent.change(input(), { target: { value: "1020" } });
    // 日本語 IME 変換中の Enter（keyCode 229）は無視
    key(input(), "Enter", { keyCode: 229 });
    await flush();
    expect(onEdit).not.toHaveBeenCalled();
    // 変換確定後の Enter で 1 回だけ送信
    key(input(), "Enter");
    // 送信中に Enter や矢印を連打しても二重送信・移動しない
    key(input(), "Enter");
    key(g, "ArrowDown");
    expect(onEdit).toHaveBeenCalledTimes(1);
    finish(true);
    await flush();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(active().getAttribute("aria-label")).toBe("8091 A駅");
  });

  it("図表のダブルクリック（reveal）で逆向きの列車を開くと自動で上りに切り替わる（T-406）", () => {
    const onEdit = vi.fn(async (_e: CellEdit) => true);
    const onSelect = vi.fn();
    const { rerender } = render(
      <TimetableGrid
        view={view}
        selected={3}
        busy={false}
        reveal={{ id: 3, seq: 1 }}
        onSelect={onSelect}
        onEdit={onEdit}
      />,
    );
    expect(screen.getByRole("grid", { name: "時刻表（上り）" })).toBeTruthy();
    // 下り列車をダブルクリックすると下りへ戻る
    rerender(
      <TimetableGrid
        view={view}
        selected={1}
        busy={false}
        reveal={{ id: 1, seq: 2 }}
        onSelect={onSelect}
        onEdit={onEdit}
      />,
    );
    expect(screen.getByRole("grid", { name: "時刻表（下り）" })).toBeTruthy();
  });
});

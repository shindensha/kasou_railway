// trace: T-406
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DiagramView, StopView, TrainView } from "../ipc";
import { DiagramCanvas } from "./DiagramCanvas";
import { layout, parseTime, type Viewport } from "./draw";
import { fmtDelta, grabPoints, hitDrag, previewView, snapDrag } from "./edit";

afterEach(cleanup);

const T = (s: string) => parseTime(s)!;

function stop(
  station: number,
  km: number,
  kind: StopView["kind"],
  arr: string | null,
  dep: string | null,
): StopView {
  return {
    station,
    station_name: `駅${station}`,
    kind,
    arr: arr == null ? null : T(arr),
    dep: dep == null ? null : T(dep),
    track: null,
    min_dwell_s: null,
    km,
  };
}

function train(id: number, number: string, stops: StopView[]): TrainView {
  return {
    id,
    number,
    kind_id: 3,
    kind_name: "専用貨物",
    color: "#2c3e50",
    line_style: "dashdot",
    name: null,
    consist_id: 1,
    line_id: 1,
    reverse: false,
    margin_rate: 0.05,
    down: true,
    on_line: true,
    stops,
  };
}

const view: DiagramView = {
  lines: [{ id: 1, name: "本線" }],
  line_id: 1,
  stations: [
    { id: 0, name: "A駅", from_m: 0, to_m: 600, km: 0, tracks: [] },
    { id: 4, name: "B駅", from_m: 3700, to_m: 5300, km: 4, tracks: [] },
    { id: 8, name: "C駅", from_m: 8400, to_m: 9000, km: 8, tracks: [] },
  ],
  kinds: [],
  consists: [],
  trains: [
    train(1, "8091", [
      stop(0, 0, "origin", null, "10:00"),
      stop(4, 4, "stop", "10:04", "10:06"),
      stop(8, 8, "terminus", "10:10", null),
    ]),
  ],
  marks: [],
  conflicts: [],
  warnings: [],
};

// 9:58〜10:12 を 900 px（描く幅 780 px）に：1 px ≒ 1.08 秒
const vp: Viewport = { t0: T("9:58"), t1: T("10:12"), width: 900, height: 420 };
const L = layout(view, vp);

describe("ドラッグの当たり判定・スナップ・プレビュー（T-406）", () => {
  it("発車の点は停車時間、区間は列車全体、Shift＋区間はその駅から後", () => {
    expect(hitDrag(view, vp, L.x(T("10:06")) + 2, L.y(4))).toMatchObject({
      kind: "stop",
      train: 1,
      stop: 1,
      station: 4,
      dep0: T("10:06"),
      arr0: T("10:04"),
    });
    const mid2 = [L.x(T("10:08")), L.y(6)] as const;
    expect(hitDrag(view, vp, ...mid2)).toEqual({ kind: "move", train: 1 });
    expect(hitDrag(view, vp, ...mid2, true)).toMatchObject({ kind: "stop", stop: 1, station: 4 });
    // 最初の区間は Shift でも全体（始発の発車から後＝全体）
    expect(hitDrag(view, vp, L.x(T("10:02")), L.y(2), true)).toEqual({ kind: "move", train: 1 });
    // 停車の線分の中ほどは列車全体
    expect(hitDrag(view, vp, L.x(T("10:05")), L.y(4))).toEqual({ kind: "move", train: 1 });
    expect(hitDrag(view, vp, L.x(T("10:02")), L.y(7))).toBeNull();
  });

  it("15 秒にスナップ（Alt で 1 秒）、停車は着より前にしない", () => {
    const move = { kind: "move", train: 1 } as const;
    expect(snapDrag(move, 52_000, false)).toBe(45_000);
    expect(snapDrag(move, 53_000, false)).toBe(60_000);
    expect(snapDrag(move, 52_400, true)).toBe(52_000);
    expect(snapDrag(move, -8_000, false)).toBe(-15_000);
    const st = {
      kind: "stop",
      train: 1,
      stop: 1,
      station: 4,
      dep0: T("10:06"),
      arr0: T("10:04"),
    } as const;
    expect(snapDrag(st, 100_000, false)).toBe(105_000);
    expect(snapDrag(st, -300_000, false)).toBe(-120_000);
    expect(fmtDelta(105_000)).toBe("+1:45");
    expect(fmtDelta(-15_000)).toBe("-0:15");
  });

  it("プレビューは全体、または停車駅の発車から後だけをずらす", () => {
    const all = previewView(view, { train: 1, stop: null, dt: 60_000 }).trains[0]!.stops;
    expect(all.map((s) => [s.arr, s.dep])).toEqual([
      [null, T("10:01")],
      [T("10:05"), T("10:07")],
      [T("10:11"), null],
    ]);
    const part = previewView(view, { train: 1, stop: 1, dt: 60_000 }).trains[0]!.stops;
    expect(part.map((s) => [s.arr, s.dep])).toEqual([
      [null, T("10:00")],
      [T("10:04"), T("10:07")],
      [T("10:11"), null],
    ]);
    // 通過駅（arr == null）を Shift＋ドラッグで遅らせるプレビューは、元の通過時刻を着として停車線分を描く
    const passView: DiagramView = {
      ...view,
      trains: [
        train(1, "8091", [
          stop(0, 0, "origin", null, "10:00"),
          stop(4, 4, "pass", null, "10:04"),
          stop(8, 8, "terminus", "10:08", null),
        ]),
      ],
    };
    const passPart = previewView(passView, { train: 1, stop: 1, dt: 60_000 }).trains[0]!.stops;
    expect(passPart.map((s) => [s.arr, s.dep])).toEqual([
      [null, T("10:00")],
      [T("10:04"), T("10:05")],
      [T("10:09"), null],
    ]);
    expect(previewView(view, null)).toBe(view);
  });
});

describe("図表のドラッグ（T-406）", () => {
  function canvas(onShift = vi.fn(async () => true), onDragStop = vi.fn(async () => true)) {
    const onSelect = vi.fn();
    const onOpen = vi.fn();
    render(
      <DiagramCanvas
        view={view}
        window={[vp.t0, vp.t1]}
        onWindow={vi.fn()}
        selected={1}
        onSelect={onSelect}
        onShift={onShift}
        onDragStop={onDragStop}
        onOpen={onOpen}
      />,
    );
    return { c: screen.getByLabelText("運行図表"), onShift, onDragStop, onSelect, onOpen };
  }
  const flush = () => act(async () => {});

  it("スジを右へドラッグすると 15 秒単位で列車をずらす", async () => {
    const { c, onShift } = canvas();
    const [x, y] = c.getAttribute("data-grab-move")!.split(",").map(Number) as [number, number];
    expect(grabPoints(view, vp, 1).move).toEqual([x, y]);
    fireEvent.mouseDown(c, { clientX: x, clientY: y });
    // 50 px ≒ 53.8 秒 → 60 秒
    fireEvent.mouseMove(c, { clientX: x + 50, clientY: y });
    expect(screen.getByRole("status").textContent).toBe("移動 +1:00");
    fireEvent.mouseUp(c, { clientX: x + 50, clientY: y });
    await flush();
    expect(onShift).toHaveBeenCalledWith(1, 60_000);
  });

  it("発車の点をドラッグすると停車時間を変える。Alt で 1 秒", async () => {
    const { c, onDragStop, onShift } = canvas();
    const [x, y] = c.getAttribute("data-grab-stop")!.split(",").map(Number) as [number, number];
    fireEvent.mouseDown(c, { clientX: x, clientY: y });
    fireEvent.mouseMove(c, { clientX: x + 28, clientY: y, altKey: true });
    expect(screen.getByRole("status").textContent).toMatch(/^発車 \+0:3\d$/);
    fireEvent.mouseMove(c, { clientX: x + 28, clientY: y });
    expect(screen.getByRole("status").textContent).toBe("発車 +0:30");
    fireEvent.mouseUp(c, { clientX: x + 28, clientY: y });
    await flush();
    expect(onDragStop).toHaveBeenCalledWith(1, 4, T("10:06:30"));
    expect(onShift).not.toHaveBeenCalled();
  });

  it("動かさなければ選ぶだけ、ダブルクリックで時刻表を開く", () => {
    const { c, onShift, onSelect, onOpen } = canvas();
    const [x, y] = c.getAttribute("data-grab-move")!.split(",").map(Number) as [number, number];
    fireEvent.mouseDown(c, { clientX: x, clientY: y });
    fireEvent.mouseUp(c, { clientX: x + 1, clientY: y });
    expect(onSelect).toHaveBeenCalledWith(1);
    expect(onShift).not.toHaveBeenCalled();
    fireEvent.doubleClick(c, { clientX: x, clientY: y });
    expect(onOpen).toHaveBeenCalledWith(1);
  });

  it("右クリックは無視し、保存処理中は2回目のドラッグを受け付けない", async () => {
    let resolveShift!: (ok: boolean) => void;
    const onShift = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          resolveShift = resolve;
        }),
    );
    const { c, onOpen } = canvas(onShift);
    const [x, y] = c.getAttribute("data-grab-move")!.split(",").map(Number) as [number, number];
    // 右クリックでのドラッグ・ダブルクリックは無視
    fireEvent.mouseDown(c, { clientX: x, clientY: y, button: 2 });
    fireEvent.mouseMove(c, { clientX: x + 50, clientY: y });
    fireEvent.mouseUp(c, { clientX: x + 50, clientY: y });
    fireEvent.doubleClick(c, { clientX: x, clientY: y, button: 2 });
    expect(onShift).not.toHaveBeenCalled();
    expect(onOpen).not.toHaveBeenCalled();
    // 1回目のドラッグ開始・確定（保存完了待ち）
    fireEvent.mouseDown(c, { clientX: x, clientY: y });
    fireEvent.mouseMove(c, { clientX: x + 50, clientY: y });
    fireEvent.mouseUp(c, { clientX: x + 50, clientY: y });
    expect(onShift).toHaveBeenCalledTimes(1);
    // 保存中は次のドラッグやダブルクリックを受け付けない
    fireEvent.mouseDown(c, { clientX: x, clientY: y });
    fireEvent.mouseMove(c, { clientX: x + 50, clientY: y });
    fireEvent.mouseUp(c, { clientX: x + 50, clientY: y });
    fireEvent.doubleClick(c, { clientX: x, clientY: y });
    expect(onShift).toHaveBeenCalledTimes(1);
    expect(onOpen).not.toHaveBeenCalled();
    // 保存完了後は再び操作できる
    resolveShift(true);
    await flush();
    fireEvent.doubleClick(c, { clientX: x, clientY: y });
    expect(onOpen).toHaveBeenCalledWith(1);
  });
});

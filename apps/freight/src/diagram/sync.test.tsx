// trace: T-407
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DiagramView, TrainView } from "../ipc";
import { parseTime } from "./draw";
import { isStale, shareTrains, windowFor } from "./sync";
import { TimetableGrid } from "./TimetableGrid";
import { scrollFor, slots, visibleRange } from "./windowing";

const mocks = vi.hoisted(() => ({
  diagramView: vi.fn(),
  trainCellEdit: vi.fn(),
  trainsShift: vi.fn(),
  trainDragStop: vi.fn(),
}));
vi.mock("../ipc", async (orig) => {
  const m = await orig<typeof import("../ipc")>();
  return { ...m, api: { ...m.api, ...mocks } };
});
const { useDiagramWorkspace } = await import("./useDiagramWorkspace");

afterEach(cleanup);
beforeEach(() => Object.values(mocks).forEach((m) => m.mockReset()));

const T = (s: string) => parseTime(s)!;

function train(id: number, dep: number, down = true): TrainView {
  const stop = (station: number, kind: "origin" | "terminus", t: number) => ({
    station,
    station_name: `駅${station}`,
    kind,
    arr: kind === "terminus" ? t : null,
    dep: kind === "origin" ? t : null,
    track: null,
    min_dwell_s: null,
    km: station,
  });
  const [a, b] = down ? [0, 8] : [8, 0];
  return {
    id,
    number: String(id),
    kind_id: 5,
    kind_name: "普通",
    color: "#1f6fb2",
    line_style: "solid",
    name: null,
    consist_id: 1,
    line_id: 1,
    reverse: !down,
    margin_rate: 0.05,
    down,
    on_line: true,
    stops: [stop(a, "origin", dep), stop(b, "terminus", dep + 480_000)],
  };
}

function view(seq: number, trains: TrainView[]): DiagramView {
  return {
    seq,
    lines: [{ id: 1, name: "本線" }],
    line_id: 1,
    stations: [
      { id: 0, name: "A駅", from_m: 0, to_m: 600, km: 0, tracks: [] },
      { id: 8, name: "C駅", from_m: 8400, to_m: 9000, km: 8, tracks: [] },
    ],
    kinds: [],
    consists: [],
    trains,
    marks: [],
    conflicts: [],
    warnings: [],
  };
}
const clone = (v: DiagramView): DiagramView => JSON.parse(JSON.stringify(v));

describe("同期の部品（T-407）", () => {
  it("変わっていない列車だけ前のオブジェクトを使い回す", () => {
    const a = view(1, [train(1, T("10:00")), train(2, T("11:00"))]);
    const b = clone(a);
    b.seq = 2;
    b.trains[1]!.stops[0]!.dep = T("11:01");
    const s = shareTrains(a, b);
    expect(s.seq).toBe(2);
    expect(s.trains[0]).toBe(a.trains[0]);
    expect(s.trains[1]).not.toBe(a.trains[1]);
    expect(s.trains[1]!.stops[0]!.dep).toBe(T("11:01"));
    expect(s.stations).toBe(a.stations);
  });

  it("遅れて届いた古い結果を見分ける", () => {
    expect(isStale(view(5, []), view(4, []))).toBe(true);
    expect(isStale(view(5, []), view(6, []))).toBe(false);
    expect(isStale({ ...view(5, []), seq: undefined }, view(1, []))).toBe(false);
  });

  it("列車が見える所へ時間の範囲を動かす（見えていれば動かさない）", () => {
    const w: [number, number] = [T("10:00"), T("11:00")];
    expect(windowFor(w, train(1, T("10:10")))).toBe(w);
    // 10:58〜11:06 は右にはみ出す → 真ん中に
    expect(windowFor(w, train(1, T("10:58")))).toEqual([T("10:32"), T("11:32")]);
    // 範囲（4 分）より長い列車は、見えていればそのまま、見えなければ始発を左寄りに
    const n: [number, number] = [T("10:02"), T("10:06")];
    expect(windowFor(n, train(1, T("10:00")))).toBe(n);
    expect(windowFor(n, train(1, T("12:00")))[0]).toBe(T("12:00") - 24_000);
    expect(windowFor(w, undefined)).toBe(w);
  });

  it("見えている範囲とカーソルの列だけを、すき間つきで並べる", () => {
    expect(visibleRange(20, 76, 0, 1000, 3, 30)).toEqual([0, 20]);
    expect(visibleRange(150, 76, 760, 760, 3, 30)).toEqual([7, 23]);
    expect(visibleRange(150, 76, 999_999, 760, 3, 30)).toEqual([150, 150]);
    expect(slots(10, [4, 6], 1)).toEqual([
      { gap: 1, at: 0 },
      { index: 1 },
      { gap: 2, at: 2 },
      { index: 4 },
      { index: 5 },
      { gap: 4, at: 6 },
    ]);
    expect(slots(3, [0, 3], 1)).toEqual([{ index: 0 }, { index: 1 }, { index: 2 }]);
    expect(scrollFor(2, 10, 50, 40)).toBe(20);
    expect(scrollFor(9, 10, 50, 40)).toBe(60);
    expect(scrollFor(6, 10, 50, 40)).toBe(50);
  });
});

describe("列車が多い時刻表（T-407）", () => {
  it("見えている列だけを描き、カーソルの列は外れていても残す", () => {
    const v = view(
      1,
      Array.from({ length: 150 }, (_, i) => train(i + 1, T("5:00") + i * 300_000)),
    );
    const props = { view: v, busy: false, onSelect: vi.fn(), onEdit: vi.fn(async () => true) };
    const { container, rerender } = render(<TimetableGrid {...props} selected={null} />);
    const heads = () => screen.getAllByRole("columnheader").map((h) => h.textContent);
    expect(heads().length).toBeLessThan(30);
    expect(heads()[1]).toBe("1");
    expect(screen.getByRole("grid").getAttribute("aria-colcount")).toBe("151");
    // 図表で 100 番を選ぶと、その列が出る（カーソルの列）
    rerender(<TimetableGrid {...props} selected={100} />);
    expect(screen.getByTestId("tt-100-3").getAttribute("data-active")).toBe("true");
    // スクロールすると、その範囲の列に入れ替わる
    const box = container.querySelector(".kr-ttgrid-scroll")!;
    fireEvent.scroll(box, { target: { scrollLeft: 76 * 50 } });
    expect(heads()).toContain("51");
    expect(heads()).toContain("100");
    expect(heads()).not.toContain("2");
    // 上り（0本）へ切り替えてから下りへ戻しても、スクロール位置がリセットされ先頭列が出る
    fireEvent.click(screen.getByRole("tab", { name: "上り" }));
    fireEvent.click(screen.getByRole("tab", { name: "下り" }));
    expect(heads()).toContain("1");
    expect(heads()).toContain("2");
  });
});

describe("時刻表と図表の双方向同期（T-407）", () => {
  function Host() {
    const w = useDiagramWorkspace(true, true);
    return (
      <>
        <div>{w.center}</div>
        <div>{w.right}</div>
        <div>{w.dock}</div>
      </>
    );
  }
  const flush = () => act(async () => {});
  const canvas = () => screen.getByLabelText("運行図表");
  const grabX = () => Number(canvas().getAttribute("data-grab-move")!.split(",")[0]);

  async function open() {
    const v1 = view(1, [train(1, T("10:00")), train(2, T("10:20"), false)]);
    mocks.diagramView.mockResolvedValue(v1);
    render(<Host />);
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "時刻表" }));
    fireEvent.click(screen.getByTestId("tt-1-3"));
    return v1;
  }
  const moved = (v: DiagramView, seq: number, dep: number) => {
    const n = clone(v);
    n.seq = seq;
    n.trains[0] = train(1, dep);
    return n;
  };

  it("時刻表で直すと図表のスジが、図表でドラッグすると時刻表のセルが変わる", async () => {
    const v1 = await open();
    const x0 = grabX();
    mocks.trainCellEdit.mockResolvedValue(moved(v1, 2, T("10:05")));
    const g = screen.getByRole("grid");
    fireEvent.keyDown(g, { key: "F2" });
    const input = screen.getByRole("textbox", { name: "1 A駅 を編集" });
    fireEvent.change(input, { target: { value: "1005" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await flush();
    expect(screen.getByTestId("tt-1-3").textContent).toBe("10:05");
    expect(grabX()).toBeGreaterThan(x0);

    mocks.trainsShift.mockResolvedValue(moved(v1, 3, T("10:01")));
    const [x, y] = canvas().getAttribute("data-grab-move")!.split(",").map(Number) as [
      number,
      number,
    ];
    fireEvent.mouseDown(canvas(), { clientX: x, clientY: y });
    fireEvent.mouseMove(canvas(), { clientX: x - 80, clientY: y });
    fireEvent.mouseUp(canvas(), { clientX: x - 80, clientY: y });
    await flush();
    expect(mocks.trainsShift).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("tt-1-3").textContent).toBe("10:01");
  });

  it("結果を待つ間の編集は送らず、古い番号の結果は使わない", async () => {
    const v1 = await open();
    let reply: (v: DiagramView) => void = () => undefined;
    mocks.trainsShift.mockReturnValue(new Promise<DiagramView>((r) => (reply = r)));
    const later = screen.getByRole("button", { name: "1分繰り下げ" });
    fireEvent.click(later);
    fireEvent.click(later);
    expect(mocks.trainsShift).toHaveBeenCalledTimes(1);
    await act(async () => reply(moved(v1, 5, T("10:01"))));
    expect(screen.getByTestId("tt-1-3").textContent).toBe("10:01");
    mocks.trainsShift.mockResolvedValue(moved(v1, 4, T("9:00")));
    fireEvent.click(later);
    await flush();
    expect(mocks.trainsShift).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId("tt-1-3").textContent).toBe("10:01");
  });

  it("図表で上りの列車を選ぶと、開いている時刻表も上りになる", async () => {
    await open();
    fireEvent.click(screen.getByRole("tab", { name: "上り" }));
    fireEvent.click(screen.getByTestId("tt-2-3"));
    const [x, y] = canvas().getAttribute("data-grab-move")!.split(",").map(Number) as [
      number,
      number,
    ];
    fireEvent.click(screen.getByRole("tab", { name: "下り" }));
    fireEvent.click(screen.getByTestId("tt-1-3"));
    expect(screen.queryByTestId("tt-2-3")).toBeNull();
    fireEvent.mouseDown(canvas(), { clientX: x, clientY: y });
    fireEvent.mouseUp(canvas(), { clientX: x, clientY: y });
    expect(screen.getByTestId("tt-2-3").getAttribute("data-active")).toBe("true");
  });

  it("発車時刻変更で列順が入れ替わってもフォーカスが編集した列車に追従し、一覧の選択も同期する", async () => {
    const v1 = view(1, [train(1, T("10:00")), train(3, T("10:05")), train(2, T("10:20"), false)]);
    mocks.diagramView.mockResolvedValue(v1);
    render(<Host />);
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "時刻表" }));
    const c1 = screen.getByTestId("tt-1-3");
    c1.focus();
    fireEvent.click(c1);
    // 1番を 10:10 にして 3番（10:05）の後ろへ入れ替える
    const next = clone(v1);
    next.seq = 2;
    next.trains[0] = train(1, T("10:10"));
    mocks.trainCellEdit.mockResolvedValue(next);
    const g = screen.getByRole("grid");
    fireEvent.keyDown(g, { key: "F2" });
    const input = screen.getByRole("textbox", { name: "1 A駅 を編集" });
    fireEvent.change(input, { target: { value: "1010" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await flush();
    // 隣の 3番ではなく、移動後の 1番のセルにアクティブとフォーカスが追従する
    const moved1 = screen.getByTestId("tt-1-3");
    expect(moved1.getAttribute("data-active")).toBe("true");
    expect(document.activeElement).toBe(moved1);
    // 右の「列車の一覧」から上り列車（2番）を選ぶと、開いている時刻表も上りへ切り替わる
    fireEvent.click(screen.getByRole("button", { name: "2" }));
    expect(screen.getByTestId("tt-2-3").getAttribute("data-active")).toBe("true");
  });
});

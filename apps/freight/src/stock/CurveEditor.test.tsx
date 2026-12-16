// trace: T-303
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CurveEditor } from "./CurveEditor";
import { addPoint, curveIssues, movePoint, removePoint, valueAt, type Pt } from "./curve";

afterEach(cleanup);

const commuter: Pt[] = [
  [0, 3.0],
  [35, 3.0],
  [50, 2.2],
  [70, 1.5],
  [90, 1.0],
  [110, 0.6],
];

describe("性能曲線の操作と検証（T-303）", () => {
  it("検証はサービスと同じ規則", () => {
    expect(curveIssues(commuter, "accel")).toEqual([]);
    expect(curveIssues([], "accel")).toEqual(["点が1つもありません"]);
    expect(
      curveIssues(
        [
          [0, 3],
          [0, 2],
        ],
        "accel",
      )[0],
    ).toContain("前の点より大きく");
    expect(
      curveIssues(
        [
          [0, 3],
          [10, 25],
        ],
        "accel",
      )[0],
    ).toContain("0〜20");
    expect(
      curveIssues(
        [
          [0, 300],
          [10, 250],
        ],
        "force",
      ),
    ).toEqual([]);
    expect(
      curveIssues(
        [
          [0, 0],
          [10, 1],
        ],
        "accel",
      ),
    ).toEqual(["速度 0 の値は 0 より大きくしてください"]);
    expect(curveIssues([[-1, 1]], "decel")[0]).toContain("0 以上");
    expect(valueAt(commuter, 60)).toBeCloseTo(1.85);
    expect(valueAt(commuter, 200)).toBe(0.6);
  });

  it("点を動かすと、前後の点の間・0〜上限に収め、刻みで丸める", () => {
    // 3 番目（50 km/h）を左へ大きく動かしても 36 km/h（前の点 +1）で止まる
    const m = movePoint(commuter, 2, 10, 2.33, "accel", 120);
    expect(m[2]).toEqual([36, 2.35]);
    expect(m[1]).toEqual([35, 3]);
    // 上限を超えない、負にならない
    expect(movePoint(commuter, 3, 70, 99, "accel", 120)[3]).toEqual([70, 20]);
    expect(movePoint(commuter, 3, 70, -5, "accel", 120)[3]).toEqual([70, 0]);
    // 速度 0 の先頭の点は速度を動かさない
    expect(movePoint(commuter, 0, 20, 2.5, "accel", 120)[0]).toEqual([0, 2.5]);
    // 最後の点は最高速度まで
    expect(movePoint(commuter, 5, 500, 0.6, "accel", 120)[5]).toEqual([120, 0.6]);
    // 引張力は 1 kN 刻み
    expect(
      movePoint(
        [
          [0, 300],
          [50, 200],
        ],
        1,
        50,
        212.4,
        "force",
        100,
      )[1],
    ).toEqual([50, 212]);
    // 動かしても検証を通る
    expect(curveIssues(m, "accel")).toEqual([]);
  });

  it("点を足す・消す", () => {
    const a = addPoint(commuter, 60, "accel", 120);
    expect(a).toHaveLength(7);
    expect(a[3]).toEqual([60, 1.85]);
    expect(addPoint(commuter, 50.2, "accel", 120)).toBe(commuter);
    expect(removePoint(commuter, 2)).toHaveLength(5);
    expect(removePoint([[0, 1]], 0)).toHaveLength(1);
  });
});

describe("性能曲線エディタ（T-303）", () => {
  const setup = () => {
    const onChange = vi.fn();
    render(
      <CurveEditor
        label="加速性能"
        kind="accel"
        points={commuter}
        vmax={120}
        onChange={onChange}
      />,
    );
    return onChange;
  };

  it("点をドラッグすると値が変わる", () => {
    const onChange = setup();
    const svg = screen.getByTestId("curve-accel");
    const pt = screen.getByTestId("curve-accel-pt-3");
    // jsdom には画面座標の変換がないので、clientX/Y をグラフの座標として渡す
    fireEvent.pointerDown(pt, {
      clientX: Number(pt.getAttribute("cx")),
      clientY: Number(pt.getAttribute("cy")),
      pointerId: 1,
    });
    // 縦軸の上端（y=10）へ：上限は目盛りの上端
    fireEvent.pointerMove(svg, {
      clientX: Number(pt.getAttribute("cx")),
      clientY: 10,
      pointerId: 1,
    });
    expect(onChange).toHaveBeenCalled();
    const next = onChange.mock.calls.at(-1)![0] as Pt[];
    expect(next[3]![0]).toBe(70);
    expect(next[3]![1]).toBeGreaterThan(1.5);
    fireEvent.pointerUp(svg);
  });

  it("矢印キー・ダブルクリック・右クリック・表の数値", () => {
    const onChange = setup();
    const pt = screen.getByTestId("curve-accel-pt-2");
    fireEvent.keyDown(pt, { key: "ArrowUp" });
    expect((onChange.mock.calls.at(-1)![0] as Pt[])[2]).toEqual([50, 2.25]);
    fireEvent.keyDown(pt, { key: "ArrowRight", shiftKey: true });
    expect((onChange.mock.calls.at(-1)![0] as Pt[])[2]).toEqual([60, 2.2]);
    fireEvent.contextMenu(pt);
    expect(onChange.mock.calls.at(-1)![0]).toHaveLength(5);
    // ダブルクリック（横の座標 → 速度）で点を足す
    fireEvent.doubleClick(screen.getByTestId("curve-accel"), {
      clientX: 44 + (420 - 56) * 0.5,
      clientY: 100,
    });
    expect(onChange.mock.calls.at(-1)![0]).toHaveLength(7);
    // 表で 4 番目の値を 1.2 に
    const input = screen.getByLabelText("加速性能 4 番目の値");
    fireEvent.change(input, { target: { value: "1.2" } });
    fireEvent.blur(input);
    expect((onChange.mock.calls.at(-1)![0] as Pt[])[3]).toEqual([70, 1.2]);
    fireEvent.click(screen.getByText("点を足す"));
    expect(onChange.mock.calls.at(-1)![0]).toHaveLength(7);
  });

  it("誤りを出す", () => {
    render(
      <CurveEditor
        label="減速性能"
        kind="decel"
        points={[
          [0, 2.5],
          [0, 2],
        ]}
        vmax={95}
        onChange={() => undefined}
      />,
    );
    const box = screen.getByLabelText("減速性能の誤り");
    expect(within(box).getByText(/前の点より大きく/)).toBeTruthy();
  });
});

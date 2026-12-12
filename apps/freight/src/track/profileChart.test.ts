// trace: T-106
import { describe, expect, it } from "vitest";
import { dragVip, makeScale, niceTicks, pathD } from "./profileChart";

describe("縦断図の座標（T-106）", () => {
  it("距離と高さを画面に写す", () => {
    const sc = makeScale(1000, [0, 100], 500, 108);
    expect(sc.x(0)).toBe(0);
    expect(sc.x(1000)).toBe(500);
    // 上下に 5% の余白
    expect(sc.zMin).toBeCloseTo(-5);
    expect(sc.zMax).toBeCloseTo(105);
    expect(sc.y(sc.zMax)).toBeCloseTo(4);
    expect(sc.y(sc.zMin)).toBeCloseTo(104);
    // 高低差が小さいときも潰れない
    const flat = makeScale(1000, [3, 3], 500, 108);
    expect(flat.zMax - flat.zMin).toBeGreaterThan(10);
    expect(makeScale(0, [], 100, 100).x(0)).toBe(0);
  });

  it("水域（null）で線を切る", () => {
    const sc = makeScale(30, [0, 10], 30, 100, 0, 0);
    const d = pathD(
      [
        [0, 0],
        [10, 10],
        [20, null],
        [30, 0],
      ],
      sc,
    );
    expect(d.match(/M/g)).toHaveLength(2);
    expect(d.match(/L/g)).toHaveLength(1);
  });

  it("目盛りは 1・2・5 の刻み", () => {
    expect(niceTicks(0, 100, 4)).toEqual([0, 50, 100]);
    expect(niceTicks(-3, 7, 5)).toEqual([-2, 0, 2, 4, 6]);
    expect(niceTicks(1, 1, 3)).toEqual([]);
  });
});

describe("VIP のドラッグ（T-106）", () => {
  it("端は高さだけ、途中は前後の間に収める", () => {
    const v = [
      { s_m: 0, z_m: 0, rv_m: null },
      { s_m: 500, z_m: 5, rv_m: 2000 },
      { s_m: 1000, z_m: 0, rv_m: null },
    ];
    expect(dragVip(v, 0, 300, 3.14)[0]).toEqual({
      s_m: 0,
      z_m: 3.1,
      rv_m: null,
    });
    expect(dragVip(v, 1, 2000, 7)[1]).toEqual({ s_m: 990, z_m: 7, rv_m: 2000 });
    expect(dragVip(v, 1, -50, 7)[1]?.s_m).toBe(10);
    // 画面座標との往復
    const sc = makeScale(1000, [0, 100], 500, 108);
    expect(sc.sAt(sc.x(420))).toBeCloseTo(420);
    expect(sc.zAt(sc.y(37))).toBeCloseTo(37);
  });
});

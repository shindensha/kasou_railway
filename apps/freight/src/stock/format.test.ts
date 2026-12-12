// trace: T-301, T-304
import { describe, expect, it } from "vitest";
import { fmtCurve, fmtDuration, parseCurve, parseStops } from "./format";

describe("車両画面の変換", () => {
  it("所要時分", () => {
    expect(fmtDuration(472_759)).toBe("7分52.8秒");
    expect(fmtDuration(60_000)).toBe("1分0秒");
    expect(fmtDuration(3_723_000)).toBe("1時間02分03秒");
    expect(fmtDuration(null)).toBe("計算できません");
  });
  it("曲線の入力", () => {
    expect(parseCurve("0,330; 36,330\n60 204")).toEqual([
      [0, 330],
      [36, 330],
      [60, 204],
    ]);
    expect(parseCurve("0,1,2")).toBeNull();
    expect(parseCurve("a,b")).toBeNull();
    expect(parseCurve("")).toEqual([]);
    expect(
      fmtCurve([
        [0, 3],
        [35, 3],
      ]),
    ).toBe("0,3; 35,3");
  });
  it("停車の入力", () => {
    expect(parseStops("2000:60, 4500")).toEqual([
      { at_m: 2000, dwell_s: 60 },
      { at_m: 4500, dwell_s: 30 },
    ]);
    expect(parseStops("")).toEqual([]);
    expect(parseStops("x")).toBeNull();
    expect(parseStops("100:-1")).toBeNull();
    expect(parseStops("2000:")).toBeNull();
    expect(parseStops("2000:60:10")).toBeNull();
  });
});

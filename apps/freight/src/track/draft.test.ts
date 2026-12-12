// trace: T-105
import { describe, expect, it } from "vitest";
import { draftReducer, MAX_IPS, overlayGeoJson, parseRadius, type DraftIp } from "./draft";

describe("線形の下書き（T-105）", () => {
  it("IP を足す・消す・半径と緩和を変える", () => {
    let s: DraftIp[] = [];
    s = draftReducer(s, { type: "add", lon: 139.7, lat: 35.6 });
    s = draftReducer(s, { type: "add", lon: 139.8, lat: 35.6 });
    s = draftReducer(s, { type: "add", lon: 139.9, lat: 35.7 });
    expect(s).toHaveLength(3);
    expect(s[1]).toEqual({ lon: 139.8, lat: 35.6, radius_m: null, transition: true });
    s = draftReducer(s, { type: "setRadius", index: 1, radius: 600 });
    expect(s[1]?.radius_m).toBe(600);
    expect(draftReducer(s, { type: "setRadius", index: 1, radius: -5 })[1]?.radius_m).toBe(600);
    s = draftReducer(s, { type: "setTransition", index: 1, on: false });
    expect(s[1]?.transition).toBe(false);
    s = draftReducer(s, { type: "remove", index: 0 });
    expect(s.map((p) => p.lon)).toEqual([139.8, 139.9]);
    expect(draftReducer(s, { type: "add", lon: NaN, lat: 1 })).toHaveLength(2);
    expect(draftReducer(s, { type: "clear" })).toEqual([]);
  });

  it("上限を超えて足さない", () => {
    let s: DraftIp[] = [];
    for (let i = 0; i < MAX_IPS + 3; i++) s = draftReducer(s, { type: "add", lon: 139 + i * 1e-3, lat: 35 });
    expect(s).toHaveLength(MAX_IPS);
  });

  it("半径の入力を読む（空欄は自動・全角も可）", () => {
    expect(parseRadius("")).toBeNull();
    expect(parseRadius(" 800 ")).toBe(800);
    expect(parseRadius("６００")).toBe(600);
    expect(parseRadius("abc")).toBeUndefined();
    expect(parseRadius("0")).toBeUndefined();
  });

  it("重ねて描く GeoJSON を作る", () => {
    const ips: DraftIp[] = [
      { lon: 1, lat: 2, radius_m: null, transition: true },
      { lon: 3, lat: 4, radius_m: null, transition: true },
    ];
    const g = overlayGeoJson(ips, [
      [1, 2],
      [2, 3],
      [3, 4],
    ]);
    expect(g.ips.features.map((f) => f.properties.n)).toEqual([1, 2]);
    expect(g.line.features[0]?.geometry.coordinates).toHaveLength(3);
    expect(g.tangents.features).toHaveLength(1);
    expect(overlayGeoJson(ips.slice(0, 1), []).line.features).toHaveLength(0);
  });
});

describe("確定した線路網の GeoJSON（T-111）", () => {
  it("線路ごとに1本の線、点が1つしかない線路は描かない", async () => {
    const { networkGeoJson } = await import("./draft");
    const g = networkGeoJson([
      { id: 1, parallel: false, line: [[1, 2], [3, 4]] },
      { id: 2, parallel: true, line: [[1, 2]] },
    ]);
    expect(g.features).toHaveLength(1);
    expect(g.features[0]?.properties).toEqual({ id: 1, parallel: false });
  });
});

describe("ルート候補（T-113）", () => {
  it("下書きを候補の IP に置き換え、地図用の線を作る", async () => {
    const { draftReducer: r, candidatesGeoJson } = await import("./draft");
    const s = r([{ lon: 1, lat: 1, radius_m: 500, transition: false }], {
      type: "replace",
      ips: [
        { lon: 2, lat: 2, radius_m: null, transition: true },
        { lon: Number.NaN, lat: 2, radius_m: null, transition: true },
        { lon: 3, lat: 3, radius_m: null, transition: true },
      ],
    });
    expect(s.map((p) => p.lon)).toEqual([2, 3]);
    const g = candidatesGeoJson(
      [
        { key: "shortest", line: [[0, 0], [1, 1]] },
        { key: "gentle", line: [[0, 0], [1, 2]] },
      ],
      "gentle",
    );
    expect(g.features.map((f) => [f.properties.key, f.properties.selected])).toEqual([
      ["shortest", false],
      ["gentle", true],
    ]);
    expect(g.features[0]?.properties.color).toBe("#e67e22");
  });
});

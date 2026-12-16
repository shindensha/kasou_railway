// 拠点の形の面積（freight-world の geom.rs と同じ計算、FT-206）。描いている途中の面積の表示に使う。
// 保存する面積はサービスが計算する。
// trace: FT-206

const A = 6_378_137.0;
const F = 1 / 298.257222101;

function radii(latDeg: number): [number, number] {
  const e2 = F * (2 - F);
  const s = Math.sin((latDeg * Math.PI) / 180);
  const w = Math.sqrt(1 - e2 * s * s);
  return [(A * (1 - e2)) / (w * w * w), A / w];
}

/** 多角形の面積 [m²]（頂点の向きによらない） */
export function polygonArea(poly: readonly [number, number][]): number {
  const pts =
    poly.length > 1 && poly[0]![0] === poly.at(-1)![0] && poly[0]![1] === poly.at(-1)![1]
      ? poly.slice(0, -1)
      : poly;
  if (pts.length < 3) return 0;
  const o = [
    pts.reduce((a, p) => a + p[0], 0) / pts.length,
    pts.reduce((a, p) => a + p[1], 0) / pts.length,
  ] as const;
  const [m, n] = radii(o[1]);
  const k = Math.PI / 180;
  const q = pts.map(([lon, lat]) => [
    (lon - o[0]) * k * n * Math.cos(o[1] * k),
    (lat - o[1]) * k * m,
  ]);
  let s = 0;
  for (let i = 0; i < q.length; i++) {
    const a = q[i]!;
    const b = q[(i + 1) % q.length]!;
    s += a[0]! * b[1]! - b[0]! * a[1]!;
  }
  return Math.abs(s / 2);
}

/** 面積の表示（1 ha 以上は ha も添える） */
export function fmtArea(m2: number): string {
  const r = Math.round(m2).toLocaleString("ja-JP");
  return m2 >= 10_000 ? `${r} m²（${(m2 / 10_000).toFixed(1)} ha）` : `${r} m²`;
}

/** t の表示（桁区切り、1 t 未満は小数1桁） */
export function fmtT(t: number): string {
  return t >= 10 ? Math.round(t).toLocaleString("ja-JP") : t.toFixed(1);
}

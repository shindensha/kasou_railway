// 縦断図の座標計算（T-106）。画面の部品から切り離してテストする。
// trace: T-106

export interface Scale {
  /** 距離 [m] → x [px] */
  x: (s: number) => number;
  /** 高さ [m] → y [px] */
  y: (z: number) => number;
  /** x [px] → 距離 [m] */
  sAt: (x: number) => number;
  /** y [px] → 高さ [m] */
  zAt: (y: number) => number;
  zMin: number;
  zMax: number;
}

/** 距離と高さの範囲から縮尺を決める。高さは上下に 5% の余白、幅が 0 なら ±5m。 */
export function makeScale(
  totalLen: number,
  zs: number[],
  width: number,
  height: number,
  padTop = 4,
  padBottom = 4,
): Scale {
  const finite = zs.filter((z) => Number.isFinite(z));
  let zMin = finite.length ? Math.min(...finite) : 0;
  let zMax = finite.length ? Math.max(...finite) : 0;
  if (zMax - zMin < 10) {
    const mid = (zMax + zMin) / 2;
    zMin = mid - 5;
    zMax = mid + 5;
  }
  const pad = (zMax - zMin) * 0.05;
  zMin -= pad;
  zMax += pad;
  const len = totalLen > 0 ? totalLen : 1;
  const h = height - padTop - padBottom;
  return {
    x: (s) => (s / len) * width,
    y: (z) => padTop + ((zMax - z) / (zMax - zMin)) * h,
    sAt: (x) => (x / width) * len,
    zAt: (y) => zMax - ((y - padTop) / h) * (zMax - zMin),
    zMin,
    zMax,
  };
}

/** 折れ線の SVG パス。null（水域・欠測）で線を切る。 */
export function pathD(points: readonly (readonly [number, number | null])[], sc: Scale): string {
  let d = "";
  let pen = false;
  for (const [s, z] of points) {
    if (z === null || !Number.isFinite(z)) {
      pen = false;
      continue;
    }
    d += `${pen ? "L" : "M"}${sc.x(s).toFixed(1)},${sc.y(z).toFixed(1)}`;
    pen = true;
  }
  return d;
}

/** 構造物の色。 */
export const STRUCTURE_COLORS: Record<string, string> = {
  at_grade: "#b0b7bf",
  embankment: "#c9a26b",
  cut: "#8d6e4a",
  viaduct: "#5b7fa6",
  tunnel: "#3d3d3d",
  bridge: "#2f8fd1",
  slope: "#d9c27a",
};

/** 目盛り（見やすい刻み：1・2・5 × 10^n）。 */
export function niceTicks(min: number, max: number, count: number): number[] {
  if (!(max > min) || count < 1) return [];
  const raw = (max - min) / count;
  const p = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map((m) => m * p).find((x) => x >= raw) ?? 10 * p;
  const out: number[] = [];
  for (let v = Math.ceil(min / step) * step; v <= max + 1e-9; v += step)
    out.push(Math.round(v * 1e6) / 1e6);
  return out;
}

/** VIP を動かした後の列：端は高さだけ、途中は前後の VIP の間（10m 以上離す）。高さは 0.1m に丸める。 */
export function dragVip<T extends { s_m: number; z_m: number }>(
  vips: readonly T[],
  index: number,
  s: number,
  z: number,
): T[] {
  const last = vips.length - 1;
  const prev = vips[index - 1];
  const next = vips[index + 1];
  let ns = vips[index]?.s_m ?? s;
  if (index > 0 && index < last && prev && next)
    ns = Math.min(Math.max(s, prev.s_m + 10), next.s_m - 10);
  const nz = Math.round(z * 10) / 10;
  return vips.map((v, i) => (i === index ? { ...v, s_m: Math.round(ns * 10) / 10, z_m: nz } : v));
}

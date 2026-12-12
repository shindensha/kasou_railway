// 車両画面の表示・入力の変換（M3）。
// trace: T-301, T-304
import type { Category, StopSpec } from "../ipc";

export const CATEGORY_LABEL: Record<Category, string> = {
  emu: "電車",
  dmu: "気動車",
  loco: "機関車",
  coach: "客車",
  wagon: "貨車",
  high_speed: "高速鉄道",
};

/** 電化方式の表示（線路の属性と同じ表現） */
export const POWER_LABEL: Record<string, string> = {
  dc1500: "直流 1500V",
  dc750: "直流 750V",
  dc600: "直流 600V",
  ac20000_50: "交流 20kV 50Hz",
  ac20000_60: "交流 20kV 60Hz",
  ac25000_60: "交流 25kV 60Hz",
};

export const DEAD_LABEL: Record<string, string> = {
  dc_ac: "交直",
  ac_frequency: "交流の周波数",
  ac_phase: "交流の異相",
};

/** 所要時分の表示：「12分34.5秒」「1時間02分03秒」 */
export function fmtDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined) return "計算できません";
  const s = ms / 1000;
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s - h * 3600 - m * 60;
  const secText = Number.isInteger(sec) ? String(sec) : sec.toFixed(1);
  if (h > 0) return `${h}時間${String(m).padStart(2, "0")}分${secText.padStart(2, "0")}秒`;
  return `${m}分${secText}秒`;
}

/** 曲線の入力「0,330; 36,330」→ 点列。誤りは null */
export function parseCurve(text: string): [number, number][] | null {
  const parts = text
    .split(/[;；\n]/)
    .map((x) => x.trim())
    .filter((x) => x !== "");
  const out: [number, number][] = [];
  for (const p of parts) {
    const xs = p.split(/[,，\s]+/).filter((x) => x !== "");
    if (xs.length !== 2) return null;
    const a = Number(xs[0]);
    const b = Number(xs[1]);
    if (!Number.isFinite(a) || !Number.isFinite(b)) return null;
    out.push([a, b]);
  }
  return out;
}

export function fmtCurve(points: [number, number][]): string {
  return points.map(([a, b]) => `${a},${b}`).join("; ");
}

/** 停車の入力「2000:60, 4500」（距離 m:停車 s、停車時間を省くと 30 秒）→ 停車。誤りは null */
export function parseStops(text: string): StopSpec[] | null {
  const parts = text
    .split(/[,，、\n]/)
    .map((x) => x.trim())
    .filter((x) => x !== "");
  const out: StopSpec[] = [];
  for (const p of parts) {
    const segs = p.split(/[:：]/);
    if (segs.length > 2) return null;
    const a = segs[0]?.trim() ?? "";
    const b = segs[1]?.trim();
    if (a === "" || (segs.length === 2 && b === "")) return null;
    const at = Number(a);
    const dwell = b === undefined ? 30 : Number(b);
    if (!Number.isFinite(at) || !Number.isFinite(dwell) || dwell < 0) return null;
    out.push({ at_m: at, dwell_s: dwell });
  }
  return out;
}

/** 1桁に丸めた数の表示（末尾の 0 を省く） */
export function fmt1(x: number): string {
  return String(Math.round(x * 10) / 10);
}

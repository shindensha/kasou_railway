// 時刻表（グリッド）と図表の双方向同期（T-407、DES-06 §10.3）。
// 正本は Rust のダイヤ。どちらで直しても同じコマンドの結果（図表のデータ1つ）を両方が描く。
// - shareTrains：変わっていない列車は前のオブジェクトを使い回し、変わった列だけ描き直せるようにする
// - isStale：順番が前後して届いた古い結果を捨てる
// - windowFor：時刻表で選んだ・直した列車が図表の表示範囲の外なら、見える所へ動かす
// - markSync：編集を送ってから両方の表示が変わるまでの時間を記録する（性能の計測 `kr-sync`）
// trace: T-407
import type { DiagramView, TrainView } from "../ipc";

export const SYNC_TARGET_MS = 100;

function sameTrain(a: TrainView, b: TrainView): boolean {
  if (a === b) return true;
  const { stops: sa, ...ra } = a;
  const { stops: sb, ...rb } = b;
  const eq = (x: object, y: object) => {
    const kx = Object.keys(x) as (keyof typeof x)[];
    return kx.length === Object.keys(y).length && kx.every((k) => k in y && Object.is(x[k], y[k]));
  };
  return sa.length === sb.length && eq(ra, rb) && sa.every((s, i) => eq(s, sb[i]!));
}

/** 新しい図表のデータのうち、変わっていない列車・駅は前のオブジェクトにする。 */
export function shareTrains(prev: DiagramView, next: DiagramView): DiagramView {
  const old = new Map(prev.trains.map((t) => [t.id, t]));
  const trains = next.trains.map((t) => {
    const o = old.get(t.id);
    return o && sameTrain(o, t) ? o : t;
  });
  const stations =
    JSON.stringify(prev.stations) === JSON.stringify(next.stations) ? prev.stations : next.stations;
  return { ...next, trains, stations };
}

/** 表示中より古い結果か（番号のない結果は新しいとみなす）。 */
export function isStale(shown: DiagramView, next: DiagramView): boolean {
  return shown.seq != null && next.seq != null && next.seq < shown.seq;
}

/** 列車が表示範囲に入るように時間の範囲を動かす（入っていればそのまま。幅は変えない）。 */
export function windowFor(w: [number, number], t: TrainView | undefined): [number, number] {
  const ts = (t?.stops ?? []).flatMap((s) => [s.arr, s.dep]).filter((x): x is number => x != null);
  if (ts.length === 0) return w;
  const [a, b] = [Math.min(...ts), Math.max(...ts)];
  const span = w[1] - w[0];
  if (a >= w[0] && b <= w[1]) return w;
  if (b - a > span) {
    // 範囲より長い列車は、少しでも見えていればそのまま。見えなければ始発を左寄りに
    if (b > w[0] && a < w[1]) return w;
    return [a - span * 0.1, a + span * 0.9];
  }
  const mid = (a + b) / 2;
  return [mid - span / 2, mid + span / 2];
}

/** 編集の時間の内訳 [ms]（`start` は送った時刻、ほかはその後の時刻） */
export type SyncTimes = { start: number; reply: number; drawn: number };

/** 編集を送ってから今までを性能の計測として残し（内訳つき）、ミリ秒を返す。 */
export function markSync(t: SyncTimes): number {
  const { start } = t;
  const end = performance.now();
  try {
    performance.measure("kr-sync", {
      start,
      end,
      detail: { reply: t.reply - start, draw: t.drawn - t.reply, paint: end - t.drawn },
    });
  } catch {
    // 計測の仕組みがない環境では時間だけ返す
  }
  return end - start;
}

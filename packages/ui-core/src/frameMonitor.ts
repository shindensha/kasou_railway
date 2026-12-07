import { useEffect, useRef, useState } from "react";

/**
 * T-007 受け入れの指標「描画が遅れたフレームが 5% 未満」の判定のしきい値。
 *
 * 設計書の「16ms 超」をそのまま使うと、60Hz の画面ではフレーム間隔が 16.67ms 前後でゆらぐため、
 * 何もしていなくても半分近くが「超」になってしまう（実測：待機中で 39%）。
 * そこで「1フレーム以上抜けた」＝ 60Hz の 1.5 フレーム分（25ms）を超えた間隔を遅れたフレームとする。
 */
export const LONG_FRAME_MS = 25;

export interface FrameStats {
  frames: number;
  longFrames: number;
  /** 0〜1 */
  longRatio: number;
  maxMs: number;
  p95Ms: number;
}

/** フレーム間隔の列から統計を作る（純関数・テスト用）。 */
export function frameStats(intervals: readonly number[], longMs = LONG_FRAME_MS): FrameStats {
  const frames = intervals.length;
  if (frames === 0) return { frames: 0, longFrames: 0, longRatio: 0, maxMs: 0, p95Ms: 0 };
  const sorted = [...intervals].sort((a, b) => a - b);
  const longFrames = intervals.filter((d) => d > longMs).length;
  const p95 = sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * 0.95))] ?? 0;
  return { frames, longFrames, longRatio: longFrames / frames, maxMs: sorted[sorted.length - 1] ?? 0, p95Ms: p95 };
}

/** 計測中のフレーム間隔を記録する。`active` が false の間は止める。 */
export function useFrameMonitor(active: boolean): FrameStats {
  const intervals = useRef<number[]>([]);
  const [stats, setStats] = useState<FrameStats>(frameStats([]));
  useEffect(() => {
    if (!active) return;
    intervals.current = [];
    let last = performance.now();
    let raf = 0;
    let lastPublish = last;
    const tick = (now: number) => {
      intervals.current.push(now - last);
      last = now;
      if (now - lastPublish > 250) {
        setStats(frameStats(intervals.current));
        lastPublish = now;
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(raf);
      setStats(frameStats(intervals.current));
    };
  }, [active]);
  return stats;
}

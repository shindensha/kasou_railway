// 自動調整の操作（T-503〜T-506）：方針・方法・変更の許可・上限の設定、計算中の暫定解の表示と停止、結果。
// trace: T-505, T-506
import { useEffect, useRef, useState } from "react";
import { api, type AdjustProgress, type AdjustReport, type AdjustSettings } from "../ipc";

export const DEFAULT_SETTINGS: AdjustSettings = {
  policy: "express_first",
  method: "auto",
  max_wait_s: 600,
  allow_new_stops: true,
  allow_origin_delay: true,
  allow_track_change: true,
  time_limit_s: 30,
};

/** ソルバの名前（既定は CP-SAT。HiGHS は CP-SAT が使えないときの予備、OI-07） */
const SOLVERS: Record<string, string> = { "cp-sat": "CP-SAT ", highs: "予備の HiGHS " };

/** 秒を「3分20秒」に */
export function fmtSec(s: number): string {
  const n = Math.max(0, Math.round(Number.isFinite(s) ? s : 0));
  if (n < 60) return `${n}秒`;
  return n % 60 === 0 ? `${n / 60}分` : `${Math.floor(n / 60)}分${n % 60}秒`;
}

export function AdjustControls(p: { disabled: boolean; onRun: (s: AdjustSettings) => void }) {
  const [s, setS] = useState(DEFAULT_SETTINGS);
  const [wait, setWait] = useState("10");
  const [limit, setLimit] = useState("30");
  const set = (x: Partial<AdjustSettings>) => setS((o) => ({ ...o, ...x }));
  const num = (t: string, lo: number, hi: number) => {
    const n = Number(t);
    return t.trim() !== "" && Number.isFinite(n) && n >= lo && n <= hi ? n : null;
  };
  const waitN = num(wait, 0, 120);
  const limitN = num(limit, 5, 600);
  return (
    <>
      <div className="kr-row">
        <select
          aria-label="調整の方針"
          value={s.policy}
          onChange={(e) => set({ policy: e.target.value as AdjustSettings["policy"] })}
        >
          <option value="express_first">急行列車優先</option>
          <option value="first_come">先着列車優先</option>
          <option value="min_delay">遅れの合計を最小に</option>
        </select>
        <button
          type="button"
          disabled={p.disabled || waitN == null || limitN == null}
          onClick={() => {
            if (waitN == null || limitN == null) return;
            p.onRun({ ...s, max_wait_s: Math.round(waitN * 60), time_limit_s: limitN });
          }}
        >
          自動調整
        </button>
      </div>
      <details className="kr-adjust-set">
        <summary>調整の設定</summary>
        <label>
          方法
          <select
            aria-label="調整の方法"
            value={s.method}
            onChange={(e) => set({ method: e.target.value as AdjustSettings["method"] })}
          >
            <option value="auto">自動（解けなければ全体最適化）</option>
            <option value="local">局所修復だけ</option>
            <option value="global">全体最適化</option>
          </select>
        </label>
        <label>
          待機の上限 分
          <input aria-label="待機の上限" value={wait} onChange={(e) => setWait(e.target.value)} />
        </label>
        <label>
          計算時間の上限 秒
          <input
            aria-label="計算時間の上限"
            value={limit}
            onChange={(e) => setLimit(e.target.value)}
          />
        </label>
        {(
          [
            ["allow_new_stops", "運転停車を足してよい"],
            ["allow_origin_delay", "始発の発車を遅らせてよい"],
            ["allow_track_change", "番線を変えてよい"],
          ] as const
        ).map(([k, label]) => (
          <label key={k} className="kr-check">
            <input
              type="checkbox"
              checked={s[k]}
              onChange={(e) => set({ [k]: e.target.checked })}
            />
            {label}
          </label>
        ))}
        {waitN == null ? <p className="kr-warn">待機の上限は 0〜120 分にしてください。</p> : null}
        {limitN == null ? (
          <p className="kr-warn">計算時間の上限は 5〜600 秒にしてください。</p>
        ) : null}
        <p className="kr-small">
          時刻か番線を固定した所と、「自動調整で変えない」列車は、どの設定でも変えません。
        </p>
      </details>
    </>
  );
}

/** 計算中：暫定解を出し、途中で止められる。 */
export function AdjustRunning(p: { poll?: () => Promise<AdjustProgress> }) {
  const [now, setNow] = useState<AdjustProgress | null>(null);
  const [sec, setSec] = useState(0);
  const [stopping, setStopping] = useState(false);
  const poll = p.poll ?? api.adjustProgress;
  useEffect(() => {
    const t0 = Date.now();
    let alive = true;
    let pending = false;
    const id = setInterval(() => {
      setSec((Date.now() - t0) / 1000);
      if (pending) return;
      pending = true;
      poll().then(
        (x) => {
          pending = false;
          if (alive && x.running) setNow(x);
        },
        () => {
          pending = false;
        },
      );
    }, 300);
    return () => {
      alive = false;
      clearInterval(id);
    };
  }, [poll]);
  // すぐ終わる調整では出さない
  if (sec < 0.6) return null;
  const b = now?.best ?? null;
  const stop = (keep: boolean) => {
    setStopping(true);
    api.adjustStop(keep).catch(() => setStopping(false));
  };
  return (
    <section aria-label="自動調整の計算中" className="kr-track" role="status">
      <h2>
        自動調整を計算しています（{Math.floor(sec)} 秒
        {now?.time_limit_s ? `／上限 ${now.time_limit_s} 秒` : ""}）
      </h2>
      {b == null ? (
        <p>競合を順に調べています。</p>
      ) : b.unplaced > 0 ? (
        <p>まだ {b.unplaced} 本の列車が入りません。</p>
      ) : (
        <p>
          暫定解：遅れの合計 {fmtSec(b.delay_s)}（J = {b.j.toFixed(1)}、反復 {b.rounds} 回）
        </p>
      )}
      <div className="kr-row">
        <button
          type="button"
          disabled={stopping || b == null || b.unplaced > 0}
          onClick={() => stop(true)}
        >
          ここまでの案を使う
        </button>
        <button type="button" disabled={stopping} onClick={() => stop(false)}>
          やめる
        </button>
      </div>
    </section>
  );
}

/** 自動調整の結果：採った案と J、解けなければ理由。 */
export function AdjustSummary(p: { report: AdjustReport; onClose: () => void }) {
  const r = p.report;
  const how = r.global ? "全体最適化" : "自動調整";
  const box = useRef<HTMLElement>(null);
  useEffect(() => {
    // 戻り値を返さない：新しい Chromium（WebView2）の scrollIntoView は Promise を返し、
    // それを useEffect の後片付けとして返すと、この表示を消すときに例外で画面全体が消える
    void box.current?.scrollIntoView?.({ block: "start" });
  }, [r]);
  return (
    <section ref={box} aria-label="自動調整の結果" className="kr-track">
      <h2>
        {how}：
        {r.solved ? `列車 ${r.changed} 本を変更` : r.stopped ? "変更なし" : "解けませんでした"}
        {r.j != null ? `（J = ${r.j.toFixed(1)}${r.optimal ? "、最適" : ""}）` : ""}
      </h2>
      {r.solved && r.delay_s != null ? (
        <p className="kr-small">
          遅れの合計 {fmtSec(r.delay_s)}・最大 {fmtSec(r.max_delay_s ?? 0)}、計算{" "}
          {((r.elapsed_ms ?? 0) / 1000).toFixed(1)} 秒
          {r.solver ? `（${SOLVERS[r.solver] ?? r.solver}を ${r.milps ?? 0} 回使用）` : ""}
          {r.stopped ? "（途中で止めた時点の案）" : ""}
        </p>
      ) : null}
      {r.reason ? <p className="kr-warn">{r.reason}</p> : null}
      {r.steps.length > 0 ? (
        <ol>
          {r.steps.map((s, i) => (
            <li key={i}>{s}</li>
          ))}
        </ol>
      ) : null}
      <p className="kr-small">「元に戻す」で調整の前に戻せます。</p>
      <button type="button" onClick={p.onClose}>
        閉じる
      </button>
    </section>
  );
}

// 自動調整の操作（T-503〜T-507）：方針・方法・変更の許可・上限の設定、計算中の暫定解の表示と停止、結果、
// 解けなかったときの原因と対策の候補（工事の要らない対策はボタンで当てられる、T-508）。
// trace: T-505, T-506, T-507, T-508
import { useEffect, useRef, useState } from "react";
import {
  api,
  type AdjustDiagnosis,
  type AdjustProgress,
  type AdjustRelax,
  type AdjustReport,
  type AdjustSettings,
} from "../ipc";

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
export const SOLVERS: Record<string, string> = { "cp-sat": "CP-SAT ", highs: "予備の HiGHS " };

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
  const run = () => {
    if (p.disabled || waitN == null || limitN == null) return;
    p.onRun({ ...s, max_wait_s: Math.round(waitN * 60), time_limit_s: limitN });
  };
  // Ctrl+Shift+A：自動調整（DES-09 §6.1）
  const latest = useRef(run);
  latest.current = run;
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const a = e.key.toLowerCase() === "a";
      if (!e.ctrlKey || !e.shiftKey || e.altKey || e.metaKey || e.repeat || !a) return;
      e.preventDefault();
      latest.current();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, []);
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
          title="変更案を作ります（Ctrl+Shift+A）。採用するまでダイヤは変わりません"
          onClick={run}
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
      {now?.diagnosing ? (
        <p>競合のないダイヤが見つからないので、原因と対策を調べています。</p>
      ) : b == null ? (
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
          disabled={stopping || now?.diagnosing || b == null || b.unplaced > 0}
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

/** 解けない競合の説明：場所・矛盾している制約・対策の候補（T-507、DES-06 §7） */
function Diagnosis(p: {
  d: AdjustDiagnosis;
  busy?: boolean;
  onPick?: (train: number, at: number | null) => void;
  onFix?: (relax: AdjustRelax[]) => void;
}) {
  return (
    <div className="kr-diagnosis">
      {p.d.conflicts.map((c, i) => (
        <section key={i} aria-label={`解決できない競合 ${i + 1}`}>
          <h3>解決できない競合：{c.place}</h3>
          <p>
            関係する列車：
            {c.trains.map((t) => (
              <button key={t.id} type="button" onClick={() => p.onPick?.(t.id, c.at_ms)}>
                {t.number}
              </button>
            ))}
          </p>
          <p>
            {c.minimal
              ? "次の条件が重なっているので、競合をなくせません："
              : "次の条件の中に原因があります（時間内に絞り切れず、関係のないものも混じっています）："}
          </p>
          <ul>
            {c.causes.map((x, j) => (
              <li key={`${j}-${x}`}>{x}</li>
            ))}
          </ul>
          {c.fixes.length > 0 ? (
            <>
              <p>対策の候補（どれか1つ。J は影響の大きさで、小さいほど良い）：</p>
              <ol>
                {c.fixes.map((f, k) => (
                  <li key={k}>
                    {f.text} → {f.effect}（J = {f.j.toFixed(1)}）
                    {f.builds ? <span className="kr-tag">建設が必要</span> : null}
                    {f.apply && p.onFix ? (
                      <button
                        type="button"
                        disabled={p.busy}
                        title="この対策を当てて変更案を作ります。採用するまでダイヤは変わりません"
                        onClick={() => p.onFix?.(f.apply ?? [])}
                      >
                        この対策で案を作る
                      </button>
                    ) : null}
                    {f.solves_all === true ? null : (
                      <span className="kr-small">
                        {f.solves_all === false
                          ? " ほかの所にも対策が要ります"
                          : " 路線全体で解けるかは、時間内に確かめられませんでした"}
                      </span>
                    )}
                  </li>
                ))}
              </ol>
            </>
          ) : null}
        </section>
      ))}
      {p.d.note ? <p className="kr-warn">{p.d.note}</p> : null}
    </div>
  );
}

/** 自動調整で変更案ができなかったとき：理由と、原因・対策の候補（できた案は ProposalPanel）。 */
export function AdjustSummary(p: {
  report: AdjustReport;
  onClose: () => void;
  /** 原因の列車を押した（`at` は競合の時刻） */
  onPick?: (train: number, at: number | null) => void;
  /** すでに当てた対策 */
  relaxed?: string[];
  busy?: boolean;
  /** 対策を当てて、もう一度計算する */
  onFix?: (relax: AdjustRelax[]) => void;
}) {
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
        {how}：{r.solved ? "変える列車はありません" : r.stopped ? "変更なし" : "解けませんでした"}
        {r.j != null ? `（J = ${r.j.toFixed(1)}${r.optimal ? "、最適" : ""}）` : ""}
      </h2>
      {p.relaxed && p.relaxed.length > 0 ? (
        <p>
          当てた対策：{p.relaxed.join("、")}
          {r.solved ? "" : "（まだ足りません。ほかの対策を足せます）"}
        </p>
      ) : null}
      {r.reason ? <p className="kr-warn">{r.reason}</p> : null}
      {r.diagnosis ? (
        <Diagnosis d={r.diagnosis} busy={p.busy} onPick={p.onPick} onFix={p.onFix} />
      ) : null}
      {r.steps.length > 0 ? (
        <ol>
          {r.steps.map((s, i) => (
            <li key={i}>{s}</li>
          ))}
        </ol>
      ) : null}
      <p className="kr-small">ダイヤは変えていません。</p>
      <button type="button" onClick={p.onClose}>
        閉じる
      </button>
    </section>
  );
}

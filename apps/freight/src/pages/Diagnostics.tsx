import { useRef, useState } from "react";
import { Link } from "react-router-dom";
import { formatApiError, toast, useFrameMonitor, LONG_FRAME_MS, type ApiError } from "@kasou/ui-core";
import { api, type Progress } from "../ipc";

type NetResult = { label: string; ok: boolean; detail: string };

/** 診断：M1 の受け入れ確認を画面から行う（T-007・T-009・T-010）。 */
export function Diagnostics() {
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number }>({ done: 0, total: 1 });
  const [lastResult, setLastResult] = useState<string>("");
  const job = useRef<number | null>(null);
  const stats = useFrameMonitor(running);
  const [net, setNet] = useState<NetResult[]>([]);

  const onProgress = (p: Progress) => {
    switch (p.kind) {
      case "step":
        setProgress({ done: p.done, total: p.total });
        break;
      case "finished":
        setRunning(false);
        setLastResult(`完了（${(p.elapsed_ms / 1000).toFixed(1)} 秒）`);
        break;
      case "cancelled":
        setRunning(false);
        setLastResult("中断しました");
        break;
      case "failed":
        setRunning(false);
        setLastResult(`失敗：${p.error.message_ja}`);
        break;
      default:
        break;
    }
  };

  const startCalc = async () => {
    setRunning(true);
    setLastResult("");
    setProgress({ done: 0, total: 1 });
    try {
      job.current = await api.diagHeavyCalc(5000, onProgress);
    } catch (e) {
      setRunning(false);
      toast.error(formatApiError(e as ApiError));
    }
  };

  const netTest = async () => {
    const out: NetResult[] = [];
    // 1) WebView からの直接通信（CSP の connect-src で遮断されるはず）
    try {
      await fetch("https://example.com/", { cache: "no-store" });
      out.push({ label: "画面から example.com へ fetch", ok: false, detail: "通信できてしまいました（不具合）" });
    } catch (e) {
      out.push({ label: "画面から example.com へ fetch", ok: true, detail: `遮断されました（${String(e)}）` });
    }
    // 2) Rust 側の許可リスト
    for (const url of [
      "https://cyberjapandata.gsi.go.jp/xyz/std/5/28/12.png",
      "https://example.com/",
      "https://cyberjapandata.gsi.go.jp@evil.example/xyz/a.png",
    ]) {
      try {
        const r = await api.diagCheckUrl(url);
        const expect = url.startsWith("https://cyberjapandata.gsi.go.jp/");
        out.push({
          label: `許可リスト：${url}`,
          ok: r.allowed === expect,
          detail: r.allowed ? "許可" : `拒否（${r.reason ?? ""}）`,
        });
      } catch (e) {
        out.push({ label: `許可リスト：${url}`, ok: false, detail: formatApiError(e as ApiError) });
      }
    }
    setNet(out);
    await api.logFrontend("info", `通信制限の診断: ${out.filter((r) => r.ok).length}/${out.length} 合格`).catch(() => undefined);
  };

  const pct = Math.round((progress.done / progress.total) * 100);
  return (
    <div className="home">
      <h1>診断</h1>
      <p className="sub">
        M1 の受け入れ確認用の画面です。<Link to="/">ホームへ戻る</Link>
      </p>

      <div className="card">
        <h2>重い計算中の画面の滑らかさ（T-007）</h2>
        <p className="kr-muted">
          Rust の計算スレッドで 5 秒間計算し、その間の画面のフレーム間隔を測ります。合格の目安：描画が1フレーム以上遅れた
          （間隔が {LONG_FRAME_MS}ms を超えた）フレームが 5% 未満。
        </p>
        <div className="row">
          <button type="button" className="kr-primary" disabled={running} onClick={() => void startCalc()}>
            計算を開始
          </button>
          <button
            type="button"
            disabled={!running}
            onClick={() => job.current !== null && void api.diagCancel(job.current)}
          >
            中断
          </button>
          <progress max={100} value={pct} aria-label="進捗" /> <span>{pct}%</span>
          <span>{lastResult}</span>
        </div>
        <dl className="kv">
          <dt>フレーム数</dt>
          <dd>{stats.frames}</dd>
          <dt>{LONG_FRAME_MS}ms 超</dt>
          <dd className={stats.longRatio < 0.05 ? "ok" : "ng"}>
            {stats.longFrames}（{(stats.longRatio * 100).toFixed(1)}%）
          </dd>
          <dt>最大 / 95%点</dt>
          <dd>
            {stats.maxMs.toFixed(1)}ms / {stats.p95Ms.toFixed(1)}ms
          </dd>
        </dl>
      </div>

      <div className="card">
        <h2>通信制限（T-009）</h2>
        <div className="row">
          <button type="button" onClick={() => void netTest()}>
            確認する
          </button>
        </div>
        <ul>
          {net.map((r) => (
            <li key={r.label}>
              <span className={r.ok ? "ok" : "ng"}>{r.ok ? "合格" : "不合格"}</span> {r.label} — {r.detail}
            </li>
          ))}
        </ul>
      </div>

      <div className="card">
        <h2>エラー表示とログ（T-010）</h2>
        <p className="kr-muted">意図的に内部エラー（panic）を起こし、ダイアログとログファイルが出ることを確かめます。アプリは終了しません。</p>
        <div className="row">
          <button type="button" onClick={() => void api.diagPanic().catch(() => undefined)}>
            意図的にエラーを起こす
          </button>
          <button type="button" onClick={() => void api.openLogDir().catch((e: ApiError) => toast.error(formatApiError(e)))}>
            ログフォルダを開く
          </button>
        </div>
      </div>
    </div>
  );
}

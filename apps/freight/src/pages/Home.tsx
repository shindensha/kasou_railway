import { useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { formatApiError, toast, type ApiError } from "@kasou/ui-core";
import { api } from "../ipc";
import { useApp } from "../store";

/** ホーム：プロジェクトの新規作成・オープン（F10 §1）。 */
export function Home() {
  const nav = useNavigate();
  const { info, project, setProject } = useApp();
  const [name, setName] = useState("新しい貨物鉄道");
  const [busy, setBusy] = useState(false);

  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      toast.error(formatApiError(e as ApiError));
    } finally {
      setBusy(false);
    }
  };

  const onNew = () =>
    run(async () => {
      const p = await api.projectNew(name.trim() || "新しい貨物鉄道");
      if (p) {
        setProject(p);
        toast.success(`「${p.meta.name}」を作成しました`);
        nav("/ws/industry");
      }
    });

  const onOpen = () =>
    run(async () => {
      const p = await api.projectOpen();
      if (p) {
        setProject(p);
        const mig = p.opened_report?.migrated ?? [];
        if (mig.length > 0) toast.info("古い版のファイルを変換して開きました（元のファイルはバックアップ済み）");
        nav("/ws/industry");
      }
    });

  return (
    <div className="home">
      <h1>創造貨物鉄路</h1>
      <p className="sub">実在の地図の上に、工場・港・貨物駅・操車場を結ぶ貨物鉄道をつくる</p>

      <div className="card">
        <h2>新しく始める</h2>
        <div className="row">
          <label htmlFor="pname">プロジェクト名</label>
          <input id="pname" type="text" value={name} onChange={(e) => setName(e.target.value)} />
        </div>
        <div className="actions">
          <button type="button" className="kr-primary" disabled={busy} onClick={onNew}>
            新規作成…
          </button>
          <button type="button" disabled={busy} onClick={onOpen}>
            開く…
          </button>
          {project ? (
            <button type="button" onClick={() => nav("/ws/industry")}>
              「{project.meta.name}」に戻る
            </button>
          ) : null}
        </div>
      </div>

      <div className="card">
        <h2>このアプリについて</h2>
        <dl className="kv">
          <dt>版</dt>
          <dd>{info?.version ?? "…"}</dd>
          <dt>ログ</dt>
          <dd>{info?.log_dir ?? "…"}（外部には送信しません）</dd>
          <dt>通信</dt>
          <dd>国土地理院の地図タイルの取得のみ</dd>
        </dl>
        <div className="row">
          <Link to="/diagnostics">診断（動作確認）</Link>
        </div>
      </div>
    </div>
  );
}

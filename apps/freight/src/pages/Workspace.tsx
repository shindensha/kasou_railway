import { useEffect, useRef, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { MapView } from "../map/MapView";
import { AppShell, formatApiError, toast, type ApiError } from "@kasou/ui-core";
import { ATTRIBUTION, MODES } from "../modes";
import { api } from "../ipc";
import { useApp } from "../store";
import { useTrackWorkspace } from "../track/useTrackWorkspace";
import { useStockWorkspace } from "../stock/useStockWorkspace";
import { useStationWorkspace } from "../station/useStationWorkspace";
import { useIndustryWorkspace } from "../industry/useIndustryWorkspace";
import { useDiagramWorkspace } from "../diagram/useDiagramWorkspace";

function fmtTime(ms: number | null | undefined) {
  if (!ms) return "未保存";
  return new Date(ms).toLocaleString("ja-JP");
}

/** ワークスペースの骨格（F10 §1）。各モードの中身は工程表 F19 の各段階で作る。 */
export function Workspace() {
  const { mode = "industry" } = useParams();
  const nav = useNavigate();
  const { project, setProject } = useApp();
  const m = MODES.find((x) => x.id === mode) ?? MODES[0];
  const [attribution, setAttribution] = useState(ATTRIBUTION);
  useEffect(() => {
    api.mapAttribution().then(
      (a) => a?.text && setAttribution(a.text),
      () => undefined,
    );
  }, []);
  // 貨物駅モード（駅エリア・配線図・番線・ホーム・分岐器、M3）。番線を足すと線路網も読み直す
  const isStation = m?.id === "station";
  const trackRefresh = useRef<() => void>(() => undefined);
  const station = useStationWorkspace(isStation, project !== null, () => trackRefresh.current());
  // 地図を使うモード（M2 で地図を表示し、線路・産業の編集は各段階で足す）
  const usesMap = m?.id === "industry" || m?.id === "track" || (isStation && station.showMap);
  const isTrack = m?.id === "track";

  // 線路モード（下書き・確定した線路の編集・縦断・ルート候補・路線）。状態はモードを切り替えても残る
  const track = useTrackWorkspace(isTrack, usesMap, project !== null);
  trackRefresh.current = track.refresh;
  // 車両モード（形式・個体・編成・走行計算、M3）
  const isStock = m?.id === "stock";
  const stock = useStockWorkspace(isStock, project !== null);
  // 産業マップモード（拠点の配置・詳細、M4）
  const isIndustry = m?.id === "industry";
  const industry = useIndustryWorkspace(isIndustry, project !== null);
  // ダイヤモード（運行図表・列車・競合、M5）
  const isDiagram = m?.id === "diagram";
  const diagram = useDiagramWorkspace(isDiagram, project !== null);

  const act = (f: () => Promise<unknown>) => () =>
    void f().catch((e: ApiError) => toast.error(formatApiError(e)));

  return (
    <AppShell
      title={project ? `創造貨物鉄路 — ${project.meta.name}` : "創造貨物鉄路"}
      modes={MODES}
      current={m?.id ?? "industry"}
      onSelect={(id) => nav(`/ws/${id}`)}
      toolbar={
        <>
          <button type="button" onClick={() => nav("/")}>
            ホーム
          </button>
          <button
            type="button"
            disabled={!project}
            onClick={act(async () => {
              setProject(await api.projectSave());
              toast.success("保存しました");
            })}
          >
            保存
          </button>
          <button
            type="button"
            disabled={!project}
            onClick={act(async () => {
              toast.info(`元に戻しました：${await api.editUndo()}`);
              track.refresh();
              stock.refresh();
              station.refresh();
              industry.refresh();
              diagram.refresh();
            })}
          >
            元に戻す
          </button>
          <button
            type="button"
            disabled={!project}
            onClick={act(async () => {
              toast.info(`やり直しました：${await api.editRedo()}`);
              track.refresh();
              stock.refresh();
              station.refresh();
              industry.refresh();
              diagram.refresh();
            })}
          >
            やり直す
          </button>
        </>
      }
      right={
        isTrack ? (
          track.right
        ) : isStock ? (
          stock.right
        ) : isStation ? (
          station.right
        ) : isIndustry ? (
          industry.right
        ) : isDiagram ? (
          diagram.right
        ) : project ? (
          <dl className="kv">
            <dt>名前</dt>
            <dd>{project.meta.name}</dd>
            <dt>ファイル</dt>
            <dd>{project.path}</dd>
            <dt>シード</dt>
            <dd>{project.meta.seed}</dd>
            <dt>形式</dt>
            <dd>{project.schema_versions.map(([c, v]) => `${c} v${v}`).join("、")}</dd>
          </dl>
        ) : (
          <p className="kr-muted">
            プロジェクトが開かれていません。ホームから作成するか開いてください。
          </p>
        )
      }
      dock={
        isTrack ? (
          track.dock
        ) : isStock ? (
          stock.dock
        ) : isStation ? (
          station.dock
        ) : isIndustry ? (
          industry.dock
        ) : isDiagram ? (
          diagram.dock
        ) : (
          <p className="kr-muted">下ドック（運行図表・一覧・ログを表示する場所）</p>
        )
      }
      status={project ? `最終保存：${fmtTime(project.meta.saved_at)}` : "プロジェクトなし"}
      attribution={attribution}
    >
      {usesMap ? (
        <MapView
          attribution={attribution}
          onOpenAttribution={() =>
            void api.openAttributionLink().catch((e: ApiError) => toast.error(formatApiError(e)))
          }
          {...track.map}
          {...(isStation ? station.map : {})}
          {...(isIndustry ? industry.map : {})}
        />
      ) : isStock ? (
        stock.center
      ) : isStation ? (
        station.center
      ) : isDiagram ? (
        diagram.center
      ) : (
        <div className="placeholder">
          <div>
            <strong>{m?.label}</strong>
            <p>この画面は {m?.milestone} で作ります（工程表 F19）。</p>
          </div>
        </div>
      )}
    </AppShell>
  );
}

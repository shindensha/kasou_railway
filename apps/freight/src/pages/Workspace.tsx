import { useEffect, useMemo, useReducer, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { MapView } from "../map/MapView";
import { AppShell, formatApiError, toast, type ApiError } from "@kasou/ui-core";
import { ATTRIBUTION, MODES } from "../modes";
import { api } from "../ipc";
import { useApp } from "../store";
import { draftReducer, overlayGeoJson } from "../track/draft";
import { TrackPanel } from "../track/TrackPanel";
import { ProfilePanel } from "../track/ProfilePanel";
import { VipList } from "../track/VipList";
import type { AlignView, ProfileView, VipInput } from "../ipc";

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
    api.mapAttribution().then((a) => a?.text && setAttribution(a.text), () => undefined);
  }, []);
  // 地図を使うモード（M2 で地図を表示し、線路・産業の編集は各段階で足す）
  const usesMap = m?.id === "industry" || m?.id === "track";
  const isTrack = m?.id === "track";

  // 線形の下書き（T-105）。IP が変わるたびに Rust 側で計算し直す
  const [ips, dispatch] = useReducer(draftReducer, []);
  const [view, setView] = useState<AlignView | null>(null);
  const [alignErr, setAlignErr] = useState<string | null>(null);
  useEffect(() => {
    if (ips.length < 2) {
      setView(null);
      setAlignErr(null);
      return;
    }
    let live = true;
    const t = setTimeout(() => {
      api.alignCompute(ips).then(
        (v) => {
          if (!live) return;
          setView(v);
          setAlignErr(null);
        },
        (e: ApiError) => {
          if (!live) return;
          setView(null);
          setAlignErr(formatApiError(e));
        },
      );
    }, 120);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [ips]);
  const overlay = useMemo(() => overlayGeoJson(ips, view?.line ?? []), [ips, view]);

  // 縦断（T-106〜T-110）。平面の IP が変わったら、編集した VIP は捨てて地表から作り直す
  const [vips, setVips] = useState<VipInput[] | null>(null);
  const [lineClass, setLineClass] = useState<"main" | "submain" | "siding">("main");
  const [relaxed, setRelaxed] = useState(false);
  const [profile, setProfile] = useState<ProfileView | null>(null);
  const [profileBusy, setProfileBusy] = useState(false);
  const [profileErr, setProfileErr] = useState<string | null>(null);
  useEffect(() => setVips(null), [ips]);
  useEffect(() => {
    if (!isTrack || ips.length < 2) {
      setProfile(null);
      setProfileErr(null);
      return;
    }
    let live = true;
    const t = setTimeout(() => {
      setProfileBusy(true);
      api
        .profileCompute({ ips, vips, manual_structures: [], class: lineClass, relaxed })
        .then(
          (v) => {
            if (!live) return;
            setProfile(v);
            setProfileErr(null);
          },
          (e: ApiError) => {
            if (!live) return;
            setProfile(null);
            setProfileErr(formatApiError(e));
          },
        )
        .finally(() => live && setProfileBusy(false));
    }, 300);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [isTrack, ips, vips, lineClass, relaxed]);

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
          <button type="button" disabled={!project} onClick={act(async () => toast.info(`元に戻しました：${await api.editUndo()}`))}>
            元に戻す
          </button>
          <button type="button" disabled={!project} onClick={act(async () => toast.info(`やり直しました：${await api.editRedo()}`))}>
            やり直す
          </button>
        </>
      }
      right={
        isTrack ? (
          <>
            <TrackPanel ips={ips} view={view} error={alignErr} dispatch={dispatch} />
            <VipList view={profile} onChange={setVips} />
          </>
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
          <p className="kr-muted">プロジェクトが開かれていません。ホームから作成するか開いてください。</p>
        )
      }
      dock={
        isTrack ? (
          <ProfilePanel
            view={profile}
            busy={profileBusy}
            error={profileErr}
            lineClass={lineClass}
            relaxed={relaxed}
            edited={vips !== null}
            onClass={setLineClass}
            onRelaxed={setRelaxed}
            onReset={() => setVips(null)}
          />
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
          onOpenAttribution={() => void api.openAttributionLink().catch((e: ApiError) => toast.error(formatApiError(e)))}
          overlay={isTrack ? overlay : undefined}
          onMapClick={isTrack ? (lon, lat) => dispatch({ type: "add", lon, lat }) : undefined}
        />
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

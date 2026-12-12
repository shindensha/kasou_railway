import { useEffect, useMemo, useReducer, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { MapView } from "../map/MapView";
import { AppShell, formatApiError, toast, type ApiError } from "@kasou/ui-core";
import { ATTRIBUTION, MODES } from "../modes";
import { api } from "../ipc";
import { useApp } from "../store";
import { candidatesGeoJson, draftReducer, networkGeoJson, overlayGeoJson } from "../track/draft";
import { CandidatesPanel } from "../track/CandidatesPanel";
import { NetworkList } from "../track/NetworkList";
import { CostTable } from "../track/CostTable";
import { TrackPanel } from "../track/TrackPanel";
import { ProfilePanel } from "../track/ProfilePanel";
import { VipList } from "../track/VipList";
import type { AlignView, CandidatesView, NetView, ProfileView, VipInput } from "../ipc";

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
  const [trackCount, setTrackCount] = useState<1 | 2 | 4>(1);
  // 確定・元に戻す・やり直す・設定の変更のたびに増やし、線路網・設定・縦断（交差の判定）を読み直す
  const [netRev, setNetRev] = useState(0);
  // 建設費モード（T-114、プロジェクト設定）
  const [costMode, setCostMode] = useState(false);
  useEffect(() => {
    if (!project) {
      setCostMode(false);
      return;
    }
    let live = true;
    api.costModeGet().then(
      (on) => live && setCostMode(on),
      () => live && setCostMode(false),
    );
    return () => {
      live = false;
    };
  }, [project, netRev]);
  const toggleCost = (on: boolean) =>
    void api.costModeSet(on).then(
      () => {
        setCostMode(on);
        setNetRev((n) => n + 1);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
  useEffect(() => setVips(null), [ips]);
  useEffect(() => {
    if (!isTrack || ips.length < 2) {
      setProfile(null);
      setProfileErr(null);
      setProfileBusy(false);
      return;
    }
    let live = true;
    setProfileBusy(true);
    const t = setTimeout(() => {
      api
        .profileCompute({ ips, vips, manual_structures: [], class: lineClass, relaxed, track_count: trackCount, cost_mode: costMode })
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
  }, [isTrack, ips, vips, lineClass, relaxed, trackCount, costMode, netRev]);

  // 確定した線路網（T-111・T-116）。確定・元に戻す・やり直すのたびに読み直す
  const [net, setNet] = useState<NetView | null>(null);
  const [committing, setCommitting] = useState(false);
  useEffect(() => {
    if (!usesMap) return;
    let live = true;
    api.networkView().then(
      (v) => live && setNet(v),
      (e: ApiError) => live && toast.error(formatApiError(e)),
    );
    return () => {
      live = false;
    };
  }, [usesMap, project, netRev]);
  const netGeo = useMemo(() => (net ? networkGeoJson(net.segments) : undefined), [net]);
  const commitBlock = !project
    ? "プロジェクトを開くと確定できます"
    : ips.length < 2
      ? "IP を2つ以上置いてください"
      : profileBusy || !profile
        ? "縦断を計算しています"
        : !profile.can_commit
          ? "制約違反があるため確定できません"
          : null;
  // 自動ルート候補（T-113）
  const [cands, setCands] = useState<CandidatesView | null>(null);
  const [candBusy, setCandBusy] = useState(false);
  const [candErr, setCandErr] = useState<string | null>(null);
  const [candSel, setCandSel] = useState<string | null>(null);
  const findRoutes = () => {
    setCandBusy(true);
    setCandErr(null);
    setCands(null);
    api
      .routeCandidates({ ips, cost_mode: costMode, class: lineClass })
      .then(
        (v) => {
          setCands(v);
          setCandSel(v.candidates[0]?.key ?? null);
        },
        (e: ApiError) => setCandErr(formatApiError(e)),
      )
      .finally(() => setCandBusy(false));
  };
  const closeCands = () => {
    setCands(null);
    setCandErr(null);
    setCandSel(null);
  };
  const useCand = (key: string) => {
    const c = cands?.candidates.find((x) => x.key === key);
    if (!c) return;
    dispatch({ type: "replace", ips: c.ips });
    closeCands();
    toast.success(`下書きを「${c.name}」にしました`);
  };
  const candGeo = useMemo(() => (cands ? candidatesGeoJson(cands.candidates, candSel) : undefined), [cands, candSel]);

  const commit = () => {
    setCommitting(true);
    api
      .networkCommit({
        profile: { ips, vips, manual_structures: [], class: lineClass, relaxed, track_count: trackCount, cost_mode: costMode },
        track_count: trackCount,
      })
      .then(
        (r) => {
          toast.success(`${r.label}をしました`);
          dispatch({ type: "clear" });
          setNetRev((n) => n + 1);
        },
        (e: ApiError) => toast.error(formatApiError(e)),
      )
      .finally(() => setCommitting(false));
  };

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
          <button type="button" disabled={!project} onClick={act(async () => {
              toast.info(`元に戻しました：${await api.editUndo()}`);
              setNetRev((n) => n + 1);
            })}>
            元に戻す
          </button>
          <button type="button" disabled={!project} onClick={act(async () => {
              toast.info(`やり直しました：${await api.editRedo()}`);
              setNetRev((n) => n + 1);
            })}>
            やり直す
          </button>
        </>
      }
      right={
        isTrack ? (
          <>
            <TrackPanel
              ips={ips}
              view={view}
              error={alignErr}
              dispatch={dispatch}
              trackCount={trackCount}
              onTrackCount={setTrackCount}
              commitBlock={commitBlock}
              committing={committing}
              onCommit={commit}
              onFindRoutes={findRoutes}
              finding={candBusy}
            />
            <CandidatesPanel
              view={cands}
              busy={candBusy}
              error={candErr}
              selected={candSel}
              onSelect={setCandSel}
              onUse={useCand}
              onClose={closeCands}
            />
            <VipList view={profile} onChange={setVips} />
            <CostTable cost={profile?.cost ?? null} />
            <NetworkList net={net} />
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
            costMode={costMode}
            canSetCost={project !== null}
            onCostMode={toggleCost}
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
          network={netGeo}
          candidates={isTrack ? candGeo : undefined}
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

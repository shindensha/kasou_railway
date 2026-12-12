// 線路モードの画面のまとめ（M2 の仕上げ）：下書き・確定した線路の編集・縦断・交差・ルート候補・路線・設定。
// 状態の本体は store.ts（モードを切り替えても残る）。ここでは計算の呼び出しと、パネル・地図への受け渡しをする。
// trace: T-105, T-106, T-109, T-111, T-112, T-113, T-114, T-116
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { formatApiError, toast, type ApiError } from "@kasou/ui-core";
import {
  api,
  type AlignView,
  type CandidatesView,
  type LineInput,
  type NetCost,
  type NetView,
  type ProfileInput,
  type ProfileView,
  type SegDetail,
  type TrackSettings,
  type VipInput,
} from "../ipc";
import type { MapHit, MapViewProps } from "../map/MapView";
import { CandidatesPanel } from "./CandidatesPanel";
import { CostTable } from "./CostTable";
import {
  candidatesGeoJson,
  networkGeoJson,
  nodesGeoJson,
  overlayGeoJson,
  type DraftAction,
} from "./draft";
import { applyFix, AttrsPanel, CrossingList, ManualPanel } from "./EditPanels";
import { NetworkList } from "./NetworkList";
import { ProfilePanel } from "./ProfilePanel";
import { SegmentPanel } from "./SegmentPanel";
import {
  applyDraft,
  clearDraft,
  rescaleVips,
  startEditing,
  trackStore,
  useTrackState,
  type TrackState,
} from "./store";
import { TrackPanel } from "./TrackPanel";
import { VipList } from "./VipList";

const set = (f: (s: TrackState) => TrackState) => trackStore.set(f);

/** 点 p から線分 a–b までの距離（`dist` は2点間の距離） */
function segDist(
  p: readonly [number, number],
  a: readonly [number, number],
  b: readonly [number, number],
  dist: (x: readonly [number, number], y: readonly [number, number]) => number,
): number {
  const n = 20;
  let best = Infinity;
  for (let i = 0; i <= n; i++) {
    const t = i / n;
    best = Math.min(best, dist(p, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]));
  }
  return best;
}

export interface TrackWorkspace {
  right: ReactNode;
  dock: ReactNode;
  map: Partial<MapViewProps>;
  /** 元に戻す・やり直すの後に呼ぶ（線路網・設定・縦断を読み直す） */
  refresh: () => void;
}

export function useTrackWorkspace(
  active: boolean,
  usesMap: boolean,
  hasProject: boolean,
): TrackWorkspace {
  const st = useTrackState();
  const { ips, vips, editing } = st;
  const dispatch = (a: DraftAction) => set((s) => applyDraft(s, a));
  const [netRev, setNetRev] = useState(0);
  const refresh = () => setNetRev((n) => n + 1);

  // ---- 平面線形（T-105） ----
  const [view, setView] = useState<AlignView | null>(null);
  const [alignErr, setAlignErr] = useState<string | null>(null);
  useEffect(() => {
    if (!active || ips.length < 2) {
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
          // 編集中は VIP を新しい延長に合わせる
          set((s) =>
            s.editing && s.vips ? { ...s, vips: rescaleVips(s.vips, v.total_len_m) } : s,
          );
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
  }, [active, ips]);
  const overlay = useMemo(() => overlayGeoJson(ips, view?.line ?? []), [ips, view]);

  // ---- 設定・建設費モード（T-109・T-114） ----
  const [costMode, setCostMode] = useState(false);
  const [settings, setSettings] = useState<TrackSettings | null>(null);
  useEffect(() => {
    if (!hasProject) {
      setCostMode(false);
      setSettings(null);
      return;
    }
    let live = true;
    api.costModeGet().then(
      (on) => live && setCostMode(on),
      () => live && setCostMode(false),
    );
    api.trackSettingsGet().then(
      (t) => live && setSettings(t),
      () => live && setSettings(null),
    );
    return () => {
      live = false;
    };
  }, [hasProject, netRev]);
  const toggleCost = (on: boolean) =>
    void api.costModeSet(on).then(
      () => {
        setCostMode(on);
        refresh();
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );

  // ---- 縦断（T-106〜T-110）と交差（T-109） ----
  const profileInput = (): ProfileInput => ({
    ips,
    vips,
    manual_structures: st.structures.map((r) => ({
      kind: r.kind ?? "",
      from_m: r.from_m,
      to_m: r.to_m,
    })),
    class: st.lineClass,
    relaxed: st.relaxed,
    track_count: editing ? 1 : st.trackCount,
    cost_mode: costMode,
    level_crossings: st.levelCrossings,
    manual_speeds: st.speeds,
    switch_zones: editing?.switch_zones ?? [],
    exclude_segment: editing?.id ?? null,
  });
  const [profile, setProfile] = useState<ProfileView | null>(null);
  const [profileBusy, setProfileBusy] = useState(false);
  const [profileErr, setProfileErr] = useState<string | null>(null);
  const profileKey = JSON.stringify([
    ips,
    vips,
    st.lineClass,
    st.relaxed,
    st.trackCount,
    st.structures,
    st.speeds,
    st.levelCrossings,
    editing?.id,
    costMode,
  ]);
  useEffect(() => {
    if (!active || ips.length < 2) {
      setProfile(null);
      setProfileErr(null);
      setProfileBusy(false);
      return;
    }
    let live = true;
    setProfileBusy(true);
    const t = setTimeout(() => {
      api
        .profileCompute(profileInput())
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
    // profileInput は profileKey の中身から作る
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, profileKey, netRev]);

  // ---- 確定した線路網（T-111・T-116） ----
  const [net, setNet] = useState<NetView | null>(null);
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
  }, [usesMap, hasProject, netRev]);
  const [netCost, setNetCost] = useState<NetCost | null>(null);
  const [netCostBusy, setNetCostBusy] = useState(false);
  useEffect(() => setNetCost(null), [netRev, hasProject]);

  // ---- 選んだ線路 ----
  const [detail, setDetail] = useState<SegDetail | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (st.selected === null || !hasProject) {
      setDetail(null);
      return;
    }
    let live = true;
    api.networkDetail(st.selected).then(
      (d) => live && setDetail(d),
      () => {
        if (!live) return;
        setDetail(null);
        set((s) => ({ ...s, selected: null }));
      },
    );
    return () => {
      live = false;
    };
  }, [st.selected, hasProject, netRev]);
  // 編集中の線路が消えたら（元に戻すなど）編集をやめる
  useEffect(() => {
    if (editing && net && !net.segments.some((x) => x.id === editing.id)) set((s) => clearDraft(s));
  }, [net, editing]);
  const run = (f: () => Promise<unknown>, ok?: string) => {
    setBusy(true);
    f()
      .then(
        () => {
          if (ok) toast.success(ok);
          refresh();
        },
        (e: ApiError) => toast.error(formatApiError(e)),
      )
      .finally(() => setBusy(false));
  };

  // ---- 確定・変更の保存 ----
  const [committing, setCommitting] = useState(false);
  const commitBlock = !hasProject
    ? "プロジェクトを開くと確定できます"
    : ips.length < 2
      ? "IP を2つ以上置いてください"
      : profileBusy || !profile
        ? "縦断を計算しています"
        : !profile.can_commit
          ? "制約違反があるため確定できません"
          : null;
  const commit = () => {
    setCommitting(true);
    const done = (msg: string) => {
      toast.success(msg);
      set((s) => ({
        ...clearDraft(s),
        selected: editing ? editing.id : s.selected,
      }));
      refresh();
    };
    const p = editing
      ? api
          .networkUpdate({
            segment: editing.id,
            ips,
            vips: vips ?? profile?.vips ?? [],
            class: st.lineClass,
            attrs: st.attrs,
            attrs_to_group: true,
            structures: st.structures,
            speeds: st.speeds,
            relaxed: st.relaxed,
          })
          .then(() => done(`線路 ${editing.id} の変更を保存しました`))
      : api
          .networkCommit({
            profile: profileInput(),
            track_count: st.trackCount,
            connect_start: st.connectStart,
            connect_end: st.connectEnd,
            attrs: st.attrs,
          })
          .then((r) => done(`${r.label}をしました`));
    p.catch((e: ApiError) => toast.error(formatApiError(e))).finally(() => setCommitting(false));
  };

  // ---- 自動ルート候補（T-113） ----
  const [cands, setCands] = useState<CandidatesView | null>(null);
  const [candBusy, setCandBusy] = useState(false);
  const [candErr, setCandErr] = useState<string | null>(null);
  const [candSel, setCandSel] = useState<string | null>(null);
  const [candProgress, setCandProgress] = useState(0);
  useEffect(() => {
    if (!candBusy) return;
    const t = setInterval(() => {
      api.routeProgress().then(setCandProgress, () => undefined);
    }, 300);
    return () => clearInterval(t);
  }, [candBusy]);
  const findRoutes = () => {
    setCandBusy(true);
    setCandErr(null);
    setCands(null);
    setCandProgress(0);
    api
      .routeCandidates({ ips, cost_mode: costMode, class: st.lineClass })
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
    // 始点・終点のつなぎ先は、候補でも同じ点なので残す
    set((s) => ({
      ...applyDraft(s, { type: "replace", ips: c.ips }),
      connectStart: s.connectStart,
      connectEnd: s.connectEnd,
    }));
    closeCands();
    toast.success(`下書きを「${c.name}」にしました`);
  };

  // ---- 地図 ----
  const locked = ips.map((_, i) =>
    editing
      ? (i === 0 && editing.start_locked) || (i === ips.length - 1 && editing.end_locked)
      : false,
  );
  const onMapClick = (lon: number, lat: number, hit: MapHit | null) => {
    if (st.tool === "select") {
      set((s) => ({ ...s, selected: hit ? hit.segment : null }));
      return;
    }
    if (hit && !editing) {
      // 確定した線路の上：最初の IP なら始点、それ以外は終点として分岐でつなぐ
      const first = ips.length === 0;
      set((s) => {
        const n = applyDraft(s, { type: "add", lon: hit.lon, lat: hit.lat });
        const c = { segment: hit.segment, lon: hit.lon, lat: hit.lat };
        return first ? { ...n, connectStart: c } : { ...n, connectEnd: c };
      });
      return;
    }
    dispatch({ type: "add", lon, lat });
  };
  const netGeo = useMemo(
    () => (net ? networkGeoJson(net.segments, st.selected) : undefined),
    [net, st.selected],
  );
  const nodesGeo = useMemo(() => (net ? nodesGeoJson(net.nodes) : undefined), [net]);
  const candGeo = useMemo(
    () => (cands ? candidatesGeoJson(cands.candidates, candSel) : undefined),
    [cands, candSel],
  );
  const markers = useMemo(
    () =>
      ips.map((p, i) => ({
        lon: p.lon,
        lat: p.lat,
        locked: locked[i] === true,
      })),
    [ips, locked.join()],
  );

  // 渡り線の相手：同じ組の線路と、選んだ線路の中ほどから 30m 以内を通る線路
  const neighbors = useMemo(() => {
    if (!detail || !net) return [];
    const me = net.segments.find((x) => x.id === detail.id);
    const mid = me?.line[Math.floor((me.line.length - 1) / 2)];
    const out = new Set<number>([
      ...(detail.parent !== null ? [detail.parent] : []),
      ...detail.children,
    ]);
    if (mid) {
      const k = Math.cos((mid[1] * Math.PI) / 180);
      const dist = (a: readonly [number, number], b: readonly [number, number]) =>
        Math.hypot((a[0] - b[0]) * 111_320 * k, (a[1] - b[1]) * 110_540);
      for (const s of net.segments) {
        if (s.id === detail.id) continue;
        if (
          s.line.some((p) => dist(p, mid) < 30) ||
          s.line.some(
            (p, i) => i > 0 && segDist(mid, s.line[i - 1] as [number, number], p, dist) < 30,
          )
        )
          out.add(s.id);
      }
    }
    out.delete(detail.id);
    return [...out].filter((x) => net.segments.some((s) => s.id === x));
  }, [detail, net]);

  const vipsShown = vips ?? profile?.vips ?? null;
  const right = active ? (
    <>
      <TrackPanel
        ips={ips}
        view={view}
        error={alignErr}
        dispatch={dispatch}
        trackCount={st.trackCount}
        onTrackCount={(n) => set((s) => ({ ...s, trackCount: n }))}
        commitBlock={commitBlock}
        committing={committing}
        onCommit={commit}
        onFindRoutes={findRoutes}
        finding={candBusy}
        tool={st.tool}
        onTool={(t) => set((s) => ({ ...s, tool: t }))}
        editingId={editing?.id ?? null}
        onCancelEdit={() => set((s) => clearDraft(s))}
        locked={locked}
        connectStart={st.connectStart?.segment ?? null}
        connectEnd={st.connectEnd?.segment ?? null}
      />
      {detail && !editing ? (
        <SegmentPanel
          key={detail.id}
          detail={detail}
          neighbors={neighbors}
          busy={busy}
          onEdit={() => set((s) => startEditing(s, detail))}
          onDelete={() =>
            run(() => api.networkDelete(detail.id), `線路 ${detail.id} を削除しました`)
          }
          onDetach={() =>
            run(() => api.networkDetach(detail.id), `線路 ${detail.id} の追従を解除しました`)
          }
          onCrossover={(c) => run(() => api.networkCrossover(c), "渡り線を置きました")}
          onSwitchNumber={(node, n) => run(() => api.networkSwitchNumber(node, n))}
          onClose={() => set((s) => ({ ...s, selected: null }))}
        />
      ) : null}
      <CandidatesPanel
        view={cands}
        busy={candBusy}
        error={candErr}
        selected={candSel}
        progress={candProgress}
        onSelect={setCandSel}
        onUse={useCand}
        onClose={closeCands}
        onCancel={() => void api.routeCancel()}
      />
      {ips.length >= 2 ? (
        <AttrsPanel attrs={st.attrs} onChange={(a) => set((s) => ({ ...s, attrs: a }))} />
      ) : null}
      <VipList view={profile} onChange={(v: VipInput[]) => set((s) => ({ ...s, vips: v }))} />
      <ManualPanel
        structures={st.structures}
        speeds={st.speeds}
        onChange={(structures, speeds) => set((s) => ({ ...s, structures, speeds }))}
      />
      {profile ? (
        <CrossingList
          crossings={profile.crossings}
          levelCrossings={st.levelCrossings}
          onFix={(sm, z) => vipsShown && set((s) => ({ ...s, vips: applyFix(vipsShown, sm, z) }))}
          onToggleLevel={(seg, on) =>
            set((s) => ({
              ...s,
              levelCrossings: on
                ? [...new Set([...s.levelCrossings, seg])]
                : s.levelCrossings.filter((x) => x !== seg),
            }))
          }
        />
      ) : null}
      <CostTable cost={profile?.cost ?? null} />
      <NetworkList
        net={net}
        busy={busy}
        hasProject={hasProject}
        costMode={costMode}
        onSaveLine={(l: LineInput) =>
          run(() => api.networkLineUpdate(l), `${l.name} を保存しました`)
        }
        cost={netCost}
        costBusy={netCostBusy}
        onCost={() => {
          setNetCostBusy(true);
          api
            .networkCost()
            .then(setNetCost, (e: ApiError) => toast.error(formatApiError(e)))
            .finally(() => setNetCostBusy(false));
        }}
        settings={settings}
        onSaveSettings={(t) => run(() => api.trackSettingsSet(t), "線路の設定を保存しました")}
      />
    </>
  ) : null;

  const dock = active ? (
    <ProfilePanel
      view={profile}
      busy={profileBusy}
      error={profileErr}
      lineClass={st.lineClass}
      relaxed={st.relaxed}
      edited={vips !== null}
      onClass={(c) => set((s) => ({ ...s, lineClass: c }))}
      onRelaxed={(on) => set((s) => ({ ...s, relaxed: on }))}
      onReset={() => set((s) => ({ ...s, vips: null }))}
      costMode={costMode}
      canSetCost={hasProject}
      onCostMode={toggleCost}
      onVipsChange={(v) => set((s) => ({ ...s, vips: v }))}
      onAddRange={(r) =>
        set((s) =>
          r.v_kmh ? { ...s, speeds: [...s.speeds, r] } : { ...s, structures: [...s.structures, r] },
        )
      }
    />
  ) : null;

  const map: Partial<MapViewProps> = {
    network: netGeo,
    nodes: nodesGeo,
    ...(active
      ? {
          overlay,
          candidates: candGeo,
          onMapClick,
          ipMarkers: st.tool === "draw" ? markers : [],
          onIpDrag: (i: number, lon: number, lat: number) =>
            dispatch({ type: "move", index: i, lon, lat }),
        }
      : {}),
  };
  return { right, dock, map, refresh };
}

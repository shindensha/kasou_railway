// 貨物駅モード（M3：T-201〜T-204・FT-003）。
// 中央は「地図」（駅エリアを描く・直す）と「配線図」（番線・分岐器・ホームを選んで直す）を切り替える。
// 右に駅の一覧・作成、テンプレート・配線能力・留置計画と、選んだものの属性。下ドックに駅の線路の一覧。
// 信号・軌道回路（T-207・T-208）：右に自動配置・検査、配線図に継目・信号機、地図に信号機の点。
// 進路・連動（T-209・T-210）：下に進路表、右に進路の詳細・競合と、連動で設定してみる・自己点検。
// 貨物駅の構内（FT-401）：右に操車場・引き込み線・コンテナホームの区画と、荷役区間・集配圏。
// 駅間の閉塞（T-211）：右にこの駅につながる駅間区間と閉塞方式。
// trace: T-201, T-202, T-203, T-204, FT-003, T-205, T-206, T-213, T-207, T-208, T-209, T-210, T-211, FT-401
import { useCallback, useEffect, useMemo, useState } from "react";
import { formatApiError, toast, type ApiError } from "@kasou/ui-core";
import {
  api,
  type CapabilityView,
  type FacilityLine,
  type FacilityView,
  type RoutesView,
  type RunaroundView,
  type SectionView,
  type SelfCheck,
  type SignallingView,
  type TryResult,
  type StablingResult,
  type StationDetail,
  type StationView,
  type TemplateView,
} from "../ipc";
import {
  CapabilityBadges,
  CapabilityDetail,
  StablingPlanner,
  TemplatePanel,
} from "./CapabilityPanel";
import type { AreasGeoJson, MapViewProps } from "../map/MapView";
import { PlatformInspector, SwitchInspector, TrackInspector } from "./Inspector";
import { FacilityPanel } from "./FacilityPanel";
import { facilitiesGeoJson } from "./facilityMap";
import { RunaroundPanel } from "./RunaroundPanel";
import { STATION_KINDS, classLabel, trackName, useLabel } from "./labels";
import { BlockPanel } from "./BlockPanel";
import { RouteInspector, RouteTable, RouteTryPanel, routeMarks } from "./RoutePanel";
import { Schematic, type Pick } from "./Schematic";
import { JointInspector, SignalInspector, SignallingPanel, signalsGeoJson } from "./SignalPanel";

export type StationTab = "map" | "schematic";

export function useStationWorkspace(
  active: boolean,
  hasProject: boolean,
  onNetworkChanged: () => void,
) {
  const [list, setList] = useState<StationView[]>([]);
  const [selId, setSelId] = useState<number | null>(null);
  const [detail, setDetail] = useState<StationDetail | null>(null);
  const [pick, setPick] = useState<Pick | null>(null);
  const [tab, setTab] = useState<StationTab>("map");
  const [rev, setRev] = useState(0);
  const [busy, setBusy] = useState(false);
  // 駅エリアを描いている途中の頂点（null なら描いていない）。editArea は既存の駅のエリアを直しているとき
  const [draft, setDraft] = useState<[number, number][] | null>(null);
  const [editArea, setEditArea] = useState(false);
  const [name, setName] = useState("");
  const [kind, setKind] = useState("freight");
  // 配線能力の判定の列車長・結果、テンプレート、留置計画（T-205・T-206・T-213）
  const [capLen, setCapLen] = useState(200);
  const [cap, setCap] = useState<CapabilityView | null>(null);
  const [templates, setTemplates] = useState<TemplateView[]>([]);
  const [consists, setConsists] = useState<{ id: number; name: string; length_m: number }[]>([]);
  const [stabling, setStabling] = useState<StablingResult[] | null>(null);
  // 貨物駅の構内（FT-401）
  const [facility, setFacility] = useState<FacilityView | null>(null);
  const [facLines, setFacLines] = useState<FacilityLine[]>([]);
  const [showCatchment, setShowCatchment] = useState(false);
  // 機回し（FT-009）
  const [runaround, setRunaround] = useState<RunaroundView | null>(null);
  const [runaroundErr, setRunaroundErr] = useState<string | null>(null);
  // 信号設備（T-207・T-208）
  const [sigView, setSigView] = useState<SignallingView | null>(null);
  const [showTvd, setShowTvd] = useState(false);
  const [addingJoint, setAddingJoint] = useState(false);
  // 進路・連動（T-209・T-210）
  const [routesV, setRoutesV] = useState<RoutesView | null>(null);
  const [blocks, setBlocks] = useState<SectionView[]>([]);
  const [trying, setTrying] = useState<number[]>([]);
  const [tryResults, setTryResults] = useState<TryResult[] | null>(null);
  const [selfCheck, setSelfCheck] = useState<SelfCheck | null>(null);

  const refresh = useCallback(() => setRev((n) => n + 1), []);

  useEffect(() => {
    if (!hasProject) {
      setList([]);
      setSelId(null);
      setDetail(null);
      setPick(null);
      setDraft(null);
      setEditArea(false);
      setName("");
      setKind("freight");
      setCapLen(200);
      setCap(null);
      setConsists([]);
      setStabling(null);
      setSigView(null);
      setFacility(null);
      setFacLines([]);
      setShowCatchment(false);
      setShowTvd(false);
      setAddingJoint(false);
      setRoutesV(null);
      setBlocks([]);
      setTrying([]);
      setTryResults(null);
      setSelfCheck(null);
      return;
    }
    if (!active) return;
    let alive = true;
    api.stationList().then(
      (l) => {
        if (alive) setList(l);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, hasProject, rev]);

  const current = list.find((s) => s.id === selId) ?? list[0] ?? null;
  const currentId = current?.id ?? null;
  useEffect(() => {
    if (!active || currentId === null) {
      setDetail(null);
      if (currentId === null) setPick(null);
      return;
    }
    let alive = true;
    api.stationDetail(currentId).then(
      (d) => {
        if (alive) setDetail(d);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, currentId, rev]);

  useEffect(() => {
    if (!active || currentId === null) {
      setFacility(null);
      setFacLines([]);
      return;
    }
    let alive = true;
    api.facilityView(currentId).then(
      (v) => {
        if (alive) setFacility(v);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    api.facilityMap().then(
      (v) => {
        if (alive) setFacLines(v);
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [active, currentId, rev]);

  useEffect(() => {
    if (!active || currentId === null) {
      setCap(null);
      return;
    }
    let alive = true;
    api.stationCapability(currentId, capLen).then(
      (c) => {
        if (alive) setCap(c);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, currentId, rev, capLen]);

  useEffect(() => {
    if (!active || !hasProject) return;
    let alive = true;
    Promise.all([api.stationTemplates(), api.stockView()]).then(
      ([t, v]) => {
        if (!alive) return;
        setTemplates(t);
        setConsists(
          v.consists
            .filter((c) => c.summary !== null)
            .map((c) => ({ id: c.id, name: c.name, length_m: c.summary!.length_m })),
        );
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [active, hasProject, rev]);

  useEffect(() => {
    setStabling(null);
    setRunaround(null);
    setRunaroundErr(null);
  }, [currentId, rev]);

  useEffect(() => {
    if (!active || !hasProject) return;
    let alive = true;
    api.signallingView().then(
      (v) => {
        if (alive) setSigView(v);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    api.blocksView().then(
      (v) => {
        if (alive) setBlocks(v);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    api.routesView().then(
      (v) => {
        if (alive) setRoutesV(v);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    // 進路の番号は信号・線路が変わると変わる：試す印と結果は消す
    setTrying([]);
    setTryResults(null);
    setSelfCheck(null);
    return () => {
      alive = false;
    };
  }, [active, hasProject, rev]);

  useEffect(() => {
    if (current) {
      setName(current.name);
      setKind(current.kind);
    }
  }, [current?.id, current?.name, current?.kind]); // eslint-disable-line react-hooks/exhaustive-deps

  /** 線路網を変えない読み取り・検査（refresh すると結果が消えるため op と分ける） */
  const run = async <T,>(f: () => Promise<T>): Promise<T | undefined> => {
    setBusy(true);
    try {
      return await f();
    } catch (e) {
      toast.error(formatApiError(e as ApiError));
      return undefined;
    } finally {
      setBusy(false);
    }
  };

  const op = async <T,>(f: () => Promise<T>, done?: string): Promise<T | undefined> => {
    setBusy(true);
    try {
      const r = await f();
      if (done) toast.success(done);
      return r;
    } catch (e) {
      toast.error(formatApiError(e as ApiError));
      return undefined;
    } finally {
      setBusy(false);
      refresh();
      onNetworkChanged();
    }
  };

  // ---- 地図 ----
  const areas: AreasGeoJson = useMemo(() => {
    const ring = (pts: [number, number][]) => [...pts, pts[0]!];
    const fs: AreasGeoJson["features"] = list
      .filter((s) => s.area.length >= 3 && !(editArea && s.id === currentId))
      .map((s) => ({
        type: "Feature",
        properties: { id: s.id, selected: s.id === currentId, draft: false },
        geometry: { type: "Polygon", coordinates: [ring(s.area)] },
      }));
    if (draft && draft.length >= 3) {
      fs.push({
        type: "Feature",
        properties: { id: -1, selected: true, draft: true },
        geometry: { type: "Polygon", coordinates: [ring(draft)] },
      });
    }
    return { type: "FeatureCollection", features: fs };
  }, [list, draft, currentId, editArea]);

  const curFacility = facility && current && facility.station === current.id ? facility : null;
  const facilities = useMemo(
    () => facilitiesGeoJson(facLines, current, curFacility, showCatchment),
    [facLines, current, curFacility, showCatchment],
  );

  const map: Partial<MapViewProps> = active
    ? {
        areas,
        facilities,
        signals: signalsGeoJson(sigView, pick?.kind === "signal" ? pick.id : null),
        ...(draft
          ? {
              ipMarkers: draft.map(([lon, lat]) => ({ lon, lat, locked: false })),
              onIpDrag: (i, lon, lat) =>
                setDraft((d) => (d ? d.map((p, j) => (j === i ? [lon, lat] : p)) : d)),
              onMapClick: (lon, lat) => setDraft((d) => (d ? [...d, [lon, lat]] : d)),
            }
          : { ipMarkers: [] }),
      }
    : {};

  const stopDrawing = () => {
    setDraft(null);
    setEditArea(false);
    if (current) {
      setName(current.name);
      setKind(current.kind);
    }
  };

  const center =
    tab === "schematic" ? (
      <div className="kr-stock">
        {!hasProject ? (
          <p className="kr-muted">プロジェクトを開くと、駅を作って配線を編集できます。</p>
        ) : !detail ? (
          <p className="kr-muted">
            駅がありません。右の「駅エリアを描く」で地図に駅を作ってください。
          </p>
        ) : (
          <>
            <h2>
              配線図：{detail.station.name}（{detail.station.kind_label}）
            </h2>
            {detail.tracks.length === 0 ? (
              <p className="kr-muted">
                駅エリアに線路がありません。線路モードで線路を確定するか、地図でエリアを線路にかかるよう直してください。
              </p>
            ) : (
              <>
                {cap ? <CapabilityBadges c={cap.capability} /> : null}
                <Schematic
                  detail={detail}
                  selected={pick}
                  onSelect={setPick}
                  signalling={sigView}
                  showTvd={showTvd}
                  facilities={facility}
                  routeMarks={
                    pick?.kind === "route" && routesV ? routeMarks(routesV.routes, pick.id) : null
                  }
                  onAddJoint={
                    addingJoint
                      ? (seg, at) =>
                          void op(
                            () => api.jointAdd(seg, at),
                            `継目を足しました（線路 ${seg} の ${Math.round(at)} m、軌道回路を分けました）`,
                          )
                      : undefined
                  }
                />
              </>
            )}
            <p className="kr-small">
              線をクリックすると番線、丸をクリックすると分岐器、四角をクリックするとホームを選べます。短い縦線は軌道回路の継目、旗の形の印は信号機（矢印が列車の進む向き）です。配線図は線路網と同じ線路を表示します。
            </p>
          </>
        )}
      </div>
    ) : null;

  const stationRoutes =
    routesV && currentId !== null
      ? routesV.routes.filter((r) => r.stations.includes(currentId))
      : [];
  const inspector = (() => {
    if (!pick) return null;
    if (pick.kind === "route") {
      const r = routesV?.routes.find((x) => x.index === pick.id);
      if (!r) return null;
      return (
        <RouteInspector
          route={r}
          all={routesV?.routes ?? []}
          onSelect={(i) => setPick({ kind: "route", id: i })}
        />
      );
    }
    if (pick.kind === "signal") {
      const g = sigView?.signals.find((x) => x.id === pick.id);
      if (!g) return null;
      return (
        <SignalInspector
          s={g}
          segLength={detail?.tracks.find((t) => t.id === g.segment)?.length_m ?? null}
          busy={busy}
          onSave={(u) => void op(() => api.signalUpdate(u), "信号機を保存しました")}
          onDelete={() =>
            void op(async () => {
              await api.signalRemove(g.id);
              setPick(null);
            }, "信号機を消しました")
          }
        />
      );
    }
    if (pick.kind === "joint") {
      const j = sigView?.joints.find((x) => x.id === pick.id);
      if (!j) return null;
      const tv = sigView?.tvds.find((t) =>
        t.pieces.some(
          (p) => p.segment === j.segment && p.from_m <= j.at_m + 1e-6 && j.at_m <= p.to_m + 1e-6,
        ),
      );
      return (
        <JointInspector
          j={j}
          tvdName={tv?.name ?? null}
          busy={busy}
          onDelete={() =>
            void op(async () => {
              await api.jointRemove(j.id);
              setPick(null);
            }, "継目を消しました（軌道回路をつなぎました）")
          }
        />
      );
    }
    if (!detail) return null;
    if (pick.kind === "track") {
      const t = detail.tracks.find((x) => x.id === pick.id);
      if (!t) return null;
      return (
        <TrackInspector
          key={t.id}
          track={t}
          station={detail.station.id}
          busy={busy}
          onRole={(i) => void op(() => api.stationRoleSet(i), "種別・用途を保存しました")}
          onAddPlatform={(i) =>
            void op(async () => {
              const id = await api.stationPlatformSave(i);
              setPick({ kind: "platform", id });
            }, "ホームを置きました")
          }
          onAddTrack={(i) =>
            void op(async () => {
              const id = await api.stationAddTrack(i);
              setPick({ kind: "track", id });
            }, "番線を足しました（地図の線路網にも現れます）")
          }
        />
      );
    }
    if (pick.kind === "switch") {
      const w = detail.switches.find((x) => x.node === pick.id);
      if (!w) return null;
      return (
        <SwitchInspector
          sw={w}
          busy={busy}
          onNumber={(n) => void op(() => api.networkSwitchNumber(w.node, n))}
          onSpeed={(v) => void op(() => api.stationSwitchSpeed(w.node, v))}
        />
      );
    }
    const p = detail.platforms.find((x) => x.id === pick.id);
    if (!p) return null;
    return (
      <PlatformInspector
        p={p}
        track={detail.tracks.find((x) => x.id === p.segment)}
        busy={busy}
        onSave={(i) => void op(() => api.stationPlatformSave(i), "ホームを保存しました")}
        onDelete={() =>
          void op(async () => {
            await api.stationPlatformDelete(p.id);
            setPick(null);
          }, "ホームを消しました")
        }
      />
    );
  })();

  const right = !hasProject ? (
    <p className="kr-muted">プロジェクトが開かれていません。</p>
  ) : (
    <div>
      <div className="kr-seg" role="tablist" aria-label="駅の表示">
        {(
          [
            ["map", "地図"],
            ["schematic", "配線図"],
          ] as [StationTab, string][]
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            className={tab === id ? "is-active" : ""}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>
      <section className="kr-track" aria-label="駅">
        <h2>駅（{list.length}）</h2>
        {list.length > 0 ? (
          <div className="kr-row">
            <select
              aria-label="駅を選ぶ"
              value={currentId ?? ""}
              onChange={(e) => {
                setSelId(Number(e.target.value));
                setPick(null);
                stopDrawing();
              }}
            >
              {list.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}（{s.kind_label}・線路 {s.tracks}）
                </option>
              ))}
            </select>
          </div>
        ) : null}
        {draft ? (
          <div className="kr-draw">
            <p className="kr-small">
              地図をクリックして頂点を置きます（{draft.length}{" "}
              点）。印はドラッグで動かせます。駅の線路は、長さの半分以上がエリアに入る線路です。
            </p>
            {!editArea ? (
              <div className="kr-form">
                <label>
                  駅名
                  <input
                    aria-label="新しい駅の名前"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                  />
                </label>
                <label>
                  種別
                  <select
                    aria-label="新しい駅の種別"
                    value={kind}
                    onChange={(e) => setKind(e.target.value)}
                  >
                    {STATION_KINDS.map(([c, l]) => (
                      <option key={c} value={c}>
                        {l}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
            ) : null}
            <div className="kr-row">
              <button
                type="button"
                disabled={busy || draft.length < 3 || (!editArea && name.trim() === "")}
                onClick={() =>
                  void op(
                    async () => {
                      const id = await api.stationSave(
                        editArea && current
                          ? { id: current.id, name: current.name, kind: current.kind, area: draft }
                          : { id: null, name: name.trim(), kind, area: draft },
                      );
                      setSelId(id);
                      stopDrawing();
                    },
                    editArea ? "駅エリアを直しました" : "駅を作りました",
                  )
                }
              >
                {editArea ? "エリアを保存" : "駅を作る"}
              </button>
              <button
                type="button"
                disabled={draft.length === 0}
                onClick={() => setDraft((d) => (d ? d.slice(0, -1) : d))}
              >
                最後の点を消す
              </button>
              <button type="button" onClick={stopDrawing}>
                やめる
              </button>
            </div>
          </div>
        ) : (
          <div className="kr-row">
            <button
              type="button"
              onClick={() => {
                setTab("map");
                setDraft([]);
                setEditArea(false);
                setName("");
              }}
            >
              駅エリアを描く
            </button>
            {current ? (
              <button
                type="button"
                onClick={() => {
                  setTab("map");
                  setDraft(current.area);
                  setEditArea(true);
                }}
              >
                エリアを直す
              </button>
            ) : null}
          </div>
        )}
        {current && !draft ? (
          <>
            <div className="kr-form">
              <label>
                駅名
                <input aria-label="駅名" value={name} onChange={(e) => setName(e.target.value)} />
              </label>
              <label>
                種別
                <select
                  aria-label="駅の種別"
                  value={kind}
                  onChange={(e) => setKind(e.target.value)}
                >
                  {STATION_KINDS.map(([c, l]) => (
                    <option key={c} value={c}>
                      {l}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <div className="kr-row">
              <button
                type="button"
                disabled={
                  busy || name.trim() === "" || (name === current.name && kind === current.kind)
                }
                onClick={() =>
                  void op(
                    () =>
                      api.stationSave({
                        id: current.id,
                        name: name.trim(),
                        kind,
                        area: current.area,
                      }),
                    "駅を保存しました",
                  )
                }
              >
                駅を保存
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() =>
                  void op(async () => {
                    await api.stationDelete(current.id);
                    setSelId(null);
                    setPick(null);
                  }, "駅を消しました（線路は残ります）")
                }
              >
                駅を消す
              </button>
            </div>
          </>
        ) : null}
      </section>
      {tab === "schematic" ? inspector : null}
      {current && !draft ? (
        <>
          {facility && facility.station === current.id && detail ? (
            <FacilityPanel
              key={`fac-${current.id}`}
              view={facility}
              track={pick?.kind === "track" ? pick.id : null}
              main={
                detail.tracks
                  .filter((t) => t.class === "main")
                  .reduce<(typeof detail.tracks)[number] | null>(
                    (a, t) => (a === null || t.length_m > a.length_m ? t : a),
                    null,
                  )?.id ?? null
              }
              busy={busy}
              showCatchment={showCatchment}
              onShowCatchment={(v) => {
                setShowCatchment(v);
                if (v) setTab("map");
              }}
              onAddZone={(i) =>
                void op(async () => {
                  const ids = await api.facilityZoneAdd(i);
                  setTab("schematic");
                  setPick(ids[0] !== undefined ? { kind: "track", id: ids[0] } : null);
                }, "区画を置きました（地図の線路網にも現れます）")
              }
              onSaveSpot={(i) =>
                op(
                  () => api.facilitySpotSave(i).then(() => true),
                  "荷役区間を保存しました",
                ).then((r) => r === true)
              }
              onDeleteSpot={(id) =>
                op(
                  () => api.facilitySpotDelete(id).then(() => true),
                  "荷役区間を消しました（線路は残ります）",
                ).then((r) => r === true)
              }
              onSaveDock={(i) =>
                op(
                  () => api.facilityDockSave(i).then(() => true),
                  "コンテナホームを保存しました",
                ).then((r) => r === true)
              }
              onDeleteDock={(id) =>
                op(
                  () => api.facilityDockDelete(id).then(() => true),
                  "コンテナホームを消しました（線路は残ります）",
                ).then((r) => r === true)
              }
              onPickTrack={(id) => {
                setTab("schematic");
                setPick({ kind: "track", id });
              }}
            />
          ) : null}
          <TemplatePanel
            templates={templates}
            busy={busy}
            onApply={(id) =>
              void op(async () => {
                await api.stationApplyTemplate(current.id, id);
                setTab("schematic");
                setPick(null);
              }, "テンプレートを置きました（地図の線路網にも現れます）")
            }
          />
          <CapabilityDetail
            key={current.id}
            view={cap}
            len={capLen}
            onLen={setCapLen}
            nameOf={(id) => {
              const t = detail?.tracks.find((x) => x.id === id);
              return t ? trackName(t) : `線路 ${id}`;
            }}
          />
          {cap ? (
            <StablingPlanner
              key={`${current.id}-${rev}`}
              tracks={cap.yard.stabling}
              consists={consists}
              busy={busy}
              results={stabling}
              onCheck={(i) =>
                api
                  .stationStablingCheck(i)
                  .then(setStabling, (e: ApiError) => toast.error(formatApiError(e)))
              }
            />
          ) : null}
          {detail ? (
            <RunaroundPanel
              key={`ra-${current.id}`}
              tracks={detail.tracks}
              consists={consists}
              busy={busy}
              result={runaround}
              error={runaroundErr}
              onCompute={(i) => {
                setRunaroundErr(null);
                api.runaroundCompute(i).then(
                  (v) => {
                    setRunaround(v);
                  },
                  (e: ApiError) => {
                    setRunaround(null);
                    setRunaroundErr(formatApiError(e));
                  },
                );
              }}
            />
          ) : null}
        </>
      ) : null}
      {!draft ? (
        <SignallingPanel
          view={sigView}
          busy={busy}
          showTvd={showTvd}
          onShowTvd={(v) => {
            setShowTvd(v);
            if (v) setTab("schematic");
          }}
          addingJoint={addingJoint}
          onAddingJoint={(v) => {
            setAddingJoint(v);
            if (v) setTab("schematic");
          }}
          onGenerate={(aspects) =>
            void op(async () => {
              const r = await api.signallingGenerate(aspects);
              toast.success(`信号を置きました（信号機 ${r.signals}・継目 ${r.joints}）`);
            })
          }
          onClear={() =>
            void op(async () => {
              await api.signallingClear();
              setPick(null);
            }, "信号設備をすべて消しました")
          }
          onPickIssue={(signal, joint) => {
            setTab("schematic");
            if (signal !== null) setPick({ kind: "signal", id: signal });
            else if (joint !== null) setPick({ kind: "joint", id: joint });
          }}
        />
      ) : null}
      {!draft && currentId !== null ? (
        <BlockPanel
          sections={blocks.filter((b) => b.stations.includes(currentId))}
          busy={busy}
          onSet={(input) => void op(() => api.blockSet(input), "閉塞方式を変えました")}
        />
      ) : null}
      {!draft && stationRoutes.length > 0 ? (
        <RouteTryPanel
          all={routesV?.routes ?? []}
          trying={trying}
          results={tryResults}
          selfCheck={selfCheck}
          busy={busy}
          onTry={() =>
            void run(async () => {
              setTryResults(await api.routesTry(trying));
            })
          }
          onClear={() => {
            setTrying([]);
            setTryResults(null);
          }}
          onSelfCheck={() =>
            void run(async () => {
              setSelfCheck(null);
              setSelfCheck(await api.interlockSelfCheck(10_000));
            })
          }
        />
      ) : null}
    </div>
  );

  const dock =
    detail && detail.tracks.length > 0 ? (
      <>
        <table className="kr-table" aria-label="駅の線路">
          <thead>
            <tr>
              <th>番線</th>
              <th>種別</th>
              <th>用途</th>
              <th>長さ</th>
              <th>有効長（既定）</th>
              <th>優先度</th>
            </tr>
          </thead>
          <tbody>
            {detail.tracks.map((t) => (
              <tr
                key={t.id}
                className={pick?.kind === "track" && pick.id === t.id ? "is-selected" : ""}
                onClick={() => {
                  setTab("schematic");
                  setPick({ kind: "track", id: t.id });
                }}
              >
                <td>{trackName(t)}</td>
                <td>{classLabel(t.class)}</td>
                <td>{t.uses.map(useLabel).join("・")}</td>
                <td>{Math.round(t.length_m)} m</td>
                <td>{Math.round(t.default_effective_len_m)} m</td>
                <td>{t.priority}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <h3 className="kr-small">進路表（{stationRoutes.length}）</h3>
        <RouteTable
          routes={stationRoutes}
          selected={pick?.kind === "route" ? pick.id : null}
          trying={trying}
          onSelect={(i) => {
            setTab("schematic");
            setPick({ kind: "route", id: i });
          }}
          onToggleTry={(i) => {
            setTryResults(null);
            setTrying((t) => (t.includes(i) ? t.filter((x) => x !== i) : [...t, i]));
          }}
        />
      </>
    ) : (
      <p className="kr-muted">駅を選ぶと、駅の線路の一覧を表示します。</p>
    );

  return { center, right, dock, map, refresh, showMap: tab === "map" };
}

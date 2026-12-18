// 産業マップモード（M4：FT-206・FT-209・FT-211）。
// 地図に拠点（工場・倉庫・消費地など）を多角形か点で置き、種類・倍率・人口などを決める。
// 右に置く操作・拠点の一覧・選んだ拠点の属性、下ドックに選んだ拠点の詳細（規模・入出荷・日ごとの見通し）。
// trace: FT-206, FT-209, FT-211
import { useCallback, useEffect, useMemo, useState } from "react";
import { formatApiError, toast, type ApiError } from "@kasou/ui-core";
import {
  api,
  type PortDetail,
  type PortsView,
  type PortView,
  type RecipeChoice,
  type SiteDetail,
  type SiteEdit,
  type SiteInput,
  type SiteKind,
  type SiteView,
  type SitesView,
} from "../ipc";
import type { MapViewProps, PortsGeoJson, SitesGeoJson } from "../map/MapView";
import { PortDetailPanel, PortInspector } from "./PortPanels";
import { useUnderlayTools } from "./useUnderlayTools";
import { SITE_COLORS } from "../map/MapView";
import { fmtArea, fmtT, polygonArea } from "./geom";
import { SiteDetailPanel } from "./SiteDetailPanel";

/** 消費地の人口の目安（FOI-22） */
export const POPULATION_PRESETS: [string, number][] = [
  ["大都市", 1_000_000],
  ["中都市", 200_000],
  ["町", 30_000],
];

const KIND_ORDER: SiteKind[] = ["raw", "processor", "consumer", "warehouse", "city"];

type Draw =
  { shape: "polygon"; pts: [number, number][] } | { shape: "point"; at: [number, number] | null };

/** 拠点の能力の短い表示 */
export function capacityText(s: SiteView): string {
  const c = s.capacity;
  if (!c) return "—";
  if (c.storage_t !== null) return `保管 ${fmtT(c.storage_t)} t`;
  if (c.capacity_t_day !== null) return `${fmtT(c.capacity_t_day)} t/日`;
  if (s.population) return `${s.population.toLocaleString("ja-JP")} 人`;
  return "—";
}

const PORT_SIZE: Record<string, number> = { strategic: 4, hub: 3, major: 2, local: 1 };

/** 港の地図表示：港域（あれば）と位置 */
export function portsGeoJson(ports: readonly PortView[], selected: number | null): PortsGeoJson {
  const features: PortsGeoJson["features"] = [];
  for (const p of ports) {
    const props = {
      id: p.id,
      size: PORT_SIZE[p.kind] ?? 1,
      enabled: p.enabled,
      selected: p.id === selected,
    };
    if (p.area) features.push({ type: "Feature", properties: props, geometry: p.area });
    features.push({
      type: "Feature",
      properties: props,
      geometry: { type: "Point", coordinates: [p.lon, p.lat] },
    });
  }
  return { type: "FeatureCollection", features };
}

export function sitesGeoJson(
  sites: readonly SiteView[],
  selected: number | null,
  hide: number | null,
): SitesGeoJson {
  return {
    type: "FeatureCollection",
    features: sites
      .filter((s) => s.id !== hide)
      .map((s) => ({
        type: "Feature" as const,
        properties: { id: s.id, kind: s.kind ?? "", selected: s.id === selected, name: s.name },
        geometry: s.polygon
          ? { type: "Polygon" as const, coordinates: [[...s.polygon, s.polygon[0]!]] }
          : { type: "Point" as const, coordinates: [s.lon, s.lat] as [number, number] },
      })),
  };
}

function RecipeSelect({
  recipes,
  value,
  onChange,
  label,
  disabled,
}: {
  recipes: RecipeChoice[];
  value: string;
  onChange: (v: string) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <select
      aria-label={label}
      value={value}
      disabled={disabled}
      onChange={(e) => onChange(e.target.value)}
    >
      {KIND_ORDER.map((k) => {
        const rs = recipes.filter((r) => r.kind === k);
        if (rs.length === 0) return null;
        return (
          <optgroup key={k} label={rs[0]!.kind_label}>
            {rs.map((r) => (
              <option key={r.id} value={r.id}>
                {r.name}
              </option>
            ))}
          </optgroup>
        );
      })}
    </select>
  );
}

function num(v: string): number | null {
  const n = Number(v.replace(/,/g, ""));
  return v.trim() !== "" && Number.isFinite(n) ? n : null;
}

/** 選んだ拠点の属性（名前・種類・倍率・階数・人口・面積・操業）。 */
export function SiteInspector({
  site,
  recipes,
  busy,
  onSave,
  onReshape,
  onDelete,
}: {
  site: SiteView;
  recipes: RecipeChoice[];
  busy: boolean;
  onSave: (input: SiteInput) => void;
  onReshape: () => void;
  onDelete: () => void;
}) {
  const [name, setName] = useState(site.name);
  const [recipe, setRecipe] = useState(site.recipe);
  const [factor, setFactor] = useState(String(site.capacity_factor));
  const [floors, setFloors] = useState(String(site.storage_floors));
  const [pop, setPop] = useState(String(site.population ?? ""));
  const [area, setArea] = useState(String(Math.round(site.area_m2)));
  const [active, setActive] = useState(site.active);
  const kind = recipes.find((r) => r.id === recipe)?.kind ?? site.kind;
  const save = () =>
    onSave({
      recipe,
      name,
      polygon: site.polygon,
      point: site.polygon ? null : [site.lon, site.lat],
      area_m2: site.polygon ? null : num(area),
      capacity_factor: kind === "city" ? 1 : (num(factor) ?? 0),
      storage_floors:
        kind === "warehouse" ? (num(floors) === null ? 0 : Math.round(num(floors)!)) : 1,
      population: kind === "city" ? num(pop) : null,
      active,
    });
  return (
    <section className="kr-track" aria-label="選んだ拠点">
      <h2>
        {site.name}
        <span className="kr-small">（{site.kind_label}）</span>
      </h2>
      {site.warnings.map((w) => (
        <p key={w} className="kr-warn">
          {w}
        </p>
      ))}
      <div className="kr-form">
        <label>
          名前
          <input aria-label="拠点の名前" value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <label>
          種類
          <RecipeSelect recipes={recipes} value={recipe} onChange={setRecipe} label="拠点の種類" />
        </label>
        {kind === "city" ? (
          <label>
            人口
            <input aria-label="拠点の人口" value={pop} onChange={(e) => setPop(e.target.value)} />人
          </label>
        ) : (
          <label>
            能力の倍率
            <input
              aria-label="能力の倍率"
              className="kr-radius"
              value={factor}
              onChange={(e) => setFactor(e.target.value)}
            />
          </label>
        )}
        {kind === "warehouse" ? (
          <label>
            階数
            <input
              aria-label="倉庫の階数"
              className="kr-radius"
              value={floors}
              onChange={(e) => setFloors(e.target.value)}
            />
          </label>
        ) : null}
        {site.polygon ? null : (
          <label>
            面積
            <input aria-label="拠点の面積" value={area} onChange={(e) => setArea(e.target.value)} />
            m²
          </label>
        )}
        <label>
          <input type="checkbox" checked={active} onChange={() => setActive(!active)} />
          操業する
        </label>
      </div>
      <dl className="kv">
        <dt>面積</dt>
        <dd data-testid="site-area">{fmtArea(site.area_m2)}</dd>
        <dt>規模</dt>
        <dd data-testid="site-capacity">{capacityText(site)}</dd>
        <dt>形</dt>
        <dd>{site.polygon ? `多角形（${site.polygon.length} 点）` : "点"}</dd>
      </dl>
      <div className="kr-row">
        <button type="button" disabled={busy} onClick={save}>
          拠点を保存
        </button>
        {site.polygon ? (
          <button type="button" disabled={busy} onClick={onReshape}>
            形を直す
          </button>
        ) : null}
        <button type="button" disabled={busy} onClick={onDelete}>
          拠点を消す
        </button>
      </div>
    </section>
  );
}

export function useIndustryWorkspace(active: boolean, hasProject: boolean) {
  const [view, setView] = useState<SitesView | null>(null);
  const [selId, setSelId] = useState<number | null>(null);
  const [detail, setDetail] = useState<SiteDetail | null>(null);
  const [rev, setRev] = useState(0);
  const [busy, setBusy] = useState(false);
  // 新しく置く拠点
  const [recipe, setRecipe] = useState("cement_plant");
  const [shape, setShape] = useState<"polygon" | "point">("polygon");
  const [area, setArea] = useState("50000");
  const [pop, setPop] = useState("200000");
  const [draw, setDraw] = useState<Draw | null>(null);
  // 形を直している拠点
  const [reshape, setReshape] = useState<number | null>(null);
  // 港（FT-212）
  const [ports, setPorts] = useState<PortsView | null>(null);
  const [portId, setPortId] = useState<number | null>(null);
  const [portDetail, setPortDetail] = useState<PortDetail | null>(null);
  // 一覧で選んだ港・拠点へ地図を移す
  const [focus, setFocus] = useState<{
    lon: number;
    lat: number;
    zoom: number;
    key: number;
  } | null>(null);
  const flyTo = (lon: number, lat: number, zoom: number) =>
    setFocus((f) => ({ lon, lat, zoom, key: (f?.key ?? 0) + 1 }));

  const refresh = useCallback(() => setRev((n) => n + 1), []);

  useEffect(() => {
    if (!hasProject) {
      setView(null);
      setSelId(null);
      setDetail(null);
      setDraw(null);
      setReshape(null);
      setPorts(null);
      setPortId(null);
      setPortDetail(null);
      return;
    }
    if (!active) return;
    let alive = true;
    api.siteList().then(
      (v) => alive && setView(v),
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    api.portList().then(
      (v) => alive && setPorts(v),
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, hasProject, rev]);

  const sites = view?.sites ?? [];
  const recipes = view?.recipes ?? [];
  const current = sites.find((s) => s.id === selId) ?? null;
  const currentId = current?.id ?? null;

  const portList = ports?.ports ?? [];
  const curPort = portList.find((p) => p.id === portId) ?? null;
  const curPortId = curPort?.id ?? null;
  const curPortDetail = portDetail && portDetail.id === curPortId ? portDetail : null;
  useEffect(() => {
    if (!active || curPortId === null) {
      setPortDetail(null);
      return;
    }
    setPortDetail((prev) => (prev && prev.id === curPortId ? prev : null));
    let alive = true;
    api.portDetail(curPortId, 60).then(
      (d) => alive && setPortDetail(d),
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, curPortId, rev]);

  const runPort = async (e: Parameters<typeof api.portEdit>[0], done: string) => {
    setBusy(true);
    try {
      const v = await api.portEdit(e);
      setPorts(v);
      toast.success(done);
      refresh();
    } catch (x) {
      toast.error(formatApiError(x as ApiError));
    } finally {
      setBusy(false);
    }
  };
  // 下絵の表示と採用（FT-207・FT-208）
  const ul = useUnderlayTools({
    active,
    hasProject,
    recipes: view?.recipes ?? [],
    rev,
    onAdopted: (v) => {
      setView(v);
      if (v.focus !== null) {
        setSelId(v.focus);
        setPortId(null);
      }
      refresh();
    },
    onSelect: () => {
      setSelId(null);
      setPortId(null);
    },
  });
  const selectSite = (id: number | null) => {
    setSelId(id);
    if (id !== null) {
      setPortId(null);
      ul.clear();
    }
  };
  const selectPort = (id: number | null) => {
    setPortId(id);
    if (id !== null) {
      setSelId(null);
      ul.clear();
    }
  };

  const curDetail = detail && detail.id === currentId ? detail : null;
  useEffect(() => {
    if (!active || currentId === null) {
      setDetail(null);
      return;
    }
    setDetail((prev) => (prev && prev.id === currentId ? prev : null));
    let alive = true;
    api.siteDetail(currentId, 14).then(
      (d) => alive && setDetail(d),
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, currentId, rev]);

  const run = async (e: SiteEdit, done: string) => {
    setBusy(true);
    try {
      const v = await api.siteEdit(e);
      setView(v);
      if (v.focus !== null) setSelId(v.focus);
      toast.success(done);
      return true;
    } catch (x) {
      toast.error(formatApiError(x as ApiError));
      return false;
    } finally {
      setBusy(false);
      refresh();
    }
  };

  const kindOf = (id: string) => recipes.find((r) => r.id === id)?.kind;
  const newKind = kindOf(recipe);

  const finishDraw = async () => {
    if (!draw) return;
    const base: SiteInput = { recipe, capacity_factor: 1, storage_floors: 1, active: true };
    if (reshape !== null && current && draw.shape === "polygon") {
      const ok = await run(
        {
          op: "update",
          id: current.id,
          input: {
            recipe: current.recipe,
            name: current.name,
            polygon: draw.pts,
            capacity_factor: current.capacity_factor,
            storage_floors: current.storage_floors,
            population: current.population,
            active: current.active,
          },
        },
        `${current.name}の形を直しました`,
      );
      if (ok) {
        setDraw(null);
        setReshape(null);
      }
      return;
    }
    const input: SiteInput =
      draw.shape === "polygon"
        ? { ...base, polygon: draw.pts, population: newKind === "city" ? num(pop) : null }
        : {
            ...base,
            point: draw.at,
            area_m2: newKind === "city" ? null : num(area),
            population: newKind === "city" ? num(pop) : null,
          };
    if (await run({ op: "create", input }, "拠点を置きました")) setDraw(null);
  };

  const drawArea = draw?.shape === "polygon" ? polygonArea(draw.pts) : 0;
  const ck = recipes.find((r) => r.id === recipe)?.capacity_t_m2_day ?? 0;

  const geo = useMemo(() => sitesGeoJson(sites, currentId, reshape), [sites, currentId, reshape]);
  const portGeo = useMemo(() => portsGeoJson(portList, curPortId), [portList, curPortId]);

  const map: Partial<MapViewProps> = active
    ? {
        focus,
        sites: geo,
        ports: portGeo,
        ...(draw?.shape === "polygon"
          ? {
              ipMarkers: draw.pts.map(([lon, lat]) => ({ lon, lat, locked: false })),
              onIpDrag: (i: number, lon: number, lat: number) =>
                setDraw((d) =>
                  d?.shape === "polygon"
                    ? { ...d, pts: d.pts.map((p, j) => (j === i ? [lon, lat] : p)) }
                    : d,
                ),
              onMapClick: (lon: number, lat: number) =>
                setDraw((d) =>
                  d?.shape === "polygon" ? { ...d, pts: [...d.pts, [lon, lat]] } : d,
                ),
            }
          : draw?.shape === "point"
            ? {
                ipMarkers: draw.at ? [{ lon: draw.at[0], lat: draw.at[1], locked: false }] : [],
                onIpDrag: (_i: number, lon: number, lat: number) =>
                  setDraw({ shape: "point", at: [lon, lat] }),
                onMapClick: (lon: number, lat: number) =>
                  setDraw({ shape: "point", at: [lon, lat] }),
              }
            : ul.capturing
              ? ul.map
              : {
                  ipMarkers: [],
                  onSiteClick: (id: number) => selectSite(id),
                  onPortClick: (id: number) => selectPort(id),
                  ...ul.map,
                }),
      }
    : {};

  const placing = (
    <section className="kr-track" aria-label="拠点を置く">
      <h2>拠点を置く</h2>
      <div className="kr-form">
        <label>
          種類
          <RecipeSelect
            recipes={recipes}
            value={recipe}
            onChange={setRecipe}
            label="置く拠点の種類"
            disabled={reshape !== null}
          />
        </label>
        <label>
          置き方
          <select
            aria-label="置き方"
            value={shape}
            disabled={draw !== null}
            onChange={(e) => setShape(e.target.value as "polygon" | "point")}
          >
            <option value="polygon">形（多角形）を描く</option>
            <option value="point">点で置く（面積を入れる）</option>
          </select>
        </label>
        {shape === "point" && newKind !== "city" ? (
          <label>
            面積
            <input
              aria-label="置く拠点の面積"
              value={area}
              onChange={(e) => setArea(e.target.value)}
            />
            m²
          </label>
        ) : null}
        {newKind === "city" ? (
          <label>
            人口
            <input
              aria-label="置く消費地の人口"
              value={pop}
              onChange={(e) => setPop(e.target.value)}
            />
            人
          </label>
        ) : null}
      </div>
      {newKind === "city" ? (
        <div className="kr-row">
          {POPULATION_PRESETS.map(([l, n]) => (
            <button key={l} type="button" onClick={() => setPop(String(n))}>
              {l}（{n.toLocaleString("ja-JP")}人）
            </button>
          ))}
        </div>
      ) : null}
      {draw === null ? (
        <button
          type="button"
          disabled={busy || !hasProject || recipes.length === 0}
          onClick={() => {
            setReshape(null);
            setDraw(
              shape === "polygon" ? { shape: "polygon", pts: [] } : { shape: "point", at: null },
            );
          }}
        >
          {shape === "polygon" ? "形を描き始める" : "点を置き始める"}
        </button>
      ) : (
        <>
          <p className="kr-small" data-testid="site-drawing">
            {draw.shape === "polygon"
              ? `地図をクリックして頂点を足します（${draw.pts.length} 点、${fmtArea(drawArea)}${
                  reshape === null && ck > 0 && newKind !== "city"
                    ? `、能力の目安 ${fmtT(drawArea * ck)} t/日`
                    : ""
                }）。点はドラッグで動かせます。`
              : draw.at
                ? "位置を決めました。ドラッグで動かせます。"
                : "地図をクリックして位置を決めます。"}
          </p>
          <div className="kr-row">
            <button
              type="button"
              disabled={busy || (draw.shape === "polygon" ? draw.pts.length < 3 : draw.at === null)}
              onClick={() => void finishDraw()}
            >
              {reshape !== null ? "形を確定" : "拠点を確定"}
            </button>
            {draw.shape === "polygon" ? (
              <button
                type="button"
                disabled={draw.pts.length === 0}
                onClick={() => setDraw({ ...draw, pts: draw.pts.slice(0, -1) })}
              >
                1点戻す
              </button>
            ) : null}
            <button
              type="button"
              onClick={() => {
                setDraw(null);
                setReshape(null);
              }}
            >
              やめる
            </button>
          </div>
        </>
      )}
    </section>
  );

  const listPanel = (
    <section className="kr-track" aria-label="拠点の一覧">
      <h2>拠点（{sites.length}）</h2>
      {sites.length === 0 ? (
        <p className="kr-muted">まだ拠点がありません。上の「拠点を置く」で地図に置いてください。</p>
      ) : (
        <ul className="kr-list" data-testid="site-list">
          {sites.map((s) => (
            <li key={s.id}>
              <button
                type="button"
                className={s.id === currentId ? "is-active" : undefined}
                onClick={() => {
                  selectSite(s.id);
                  flyTo(s.lon, s.lat, 15);
                }}
              >
                <span
                  className="kr-swatch"
                  style={{ background: SITE_COLORS[s.kind ?? ""] ?? "#555" }}
                  aria-hidden="true"
                />
                {s.name}
                <span className="kr-small">
                  （{s.recipe_name}・{capacityText(s)}）
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );

  const portSection = (
    <section className="kr-track" aria-label="港">
      <h2>港（{portList.length}）</h2>
      {ports && ports.importable > 0 ? (
        <button
          type="button"
          disabled={busy}
          onClick={() => void runPort({ op: "import" }, "港データを取り込みました")}
        >
          港データを取り込む（{ports.importable} 港）
        </button>
      ) : null}
      {portList.length === 0 && (!ports || ports.importable === 0) ? (
        <p className="kr-muted">港データ（下絵データ）がありません。</p>
      ) : null}
      {portList.length > 0 ? (
        <ul className="kr-list" data-testid="port-list">
          {portList.map((p) => (
            <li key={p.id}>
              <button
                type="button"
                className={p.id === curPortId ? "is-active" : undefined}
                onClick={() => {
                  selectPort(p.id);
                  flyTo(p.lon, p.lat, 14);
                }}
              >
                {p.name}
                <span className="kr-small">
                  （{p.kind_label}
                  {p.enabled ? "" : "・使わない"}）
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      <p className="kr-small">港は実在の位置にあり、新しく置いたり動かしたりはできません。</p>
    </section>
  );
  const portProducts = curPortDetail?.product_names
    ? Object.entries(curPortDetail.product_names).map(([id, name]) => ({ id, name }))
    : (curPortDetail?.terminal_details ?? []).flatMap((t) =>
        t.trades.map((x) => ({ id: x.product, name: x.name })),
      );

  const right = !hasProject ? (
    <p className="kr-muted">プロジェクトを開くと、地図に工場・倉庫・消費地を置けます。</p>
  ) : (
    <>
      {placing}
      {ul.adoptPanel}
      {ul.bulkPanel}
      {listPanel}
      {portSection}
      {curPort ? (
        <PortInspector
          key={`port-${curPort.id}-${rev}-${curPortDetail ? curPortDetail.id : 0}`}
          port={curPort}
          detail={curPortDetail}
          products={portProducts}
          busy={busy}
          onSave={(u) => void runPort({ op: "update", update: u }, `${curPort.name}を保存しました`)}
        />
      ) : null}
      {current ? (
        <SiteInspector
          key={`${current.id}-${rev}`}
          site={current}
          recipes={recipes}
          busy={busy}
          onSave={(input) =>
            void run({ op: "update", id: current.id, input }, `${current.name}を保存しました`)
          }
          onReshape={() => {
            setReshape(current.id);
            setDraw({ shape: "polygon", pts: current.polygon ?? [] });
          }}
          onDelete={() => {
            void run({ op: "delete", id: current.id }, `${current.name}を消しました`).then((ok) => {
              if (ok) setSelId(null);
            });
          }}
        />
      ) : null}
    </>
  );

  const dock = !hasProject ? (
    <p className="kr-muted">プロジェクトがありません。</p>
  ) : curPortDetail && curPort ? (
    <PortDetailPanel detail={curPortDetail} attribution={ports?.attribution ?? null} />
  ) : curDetail ? (
    <SiteDetailPanel detail={curDetail} />
  ) : (
    <p className="kr-muted">拠点を選ぶと、規模・入出荷・日ごとの見通しを表示します。</p>
  );

  return { right, dock, map, refresh };
}

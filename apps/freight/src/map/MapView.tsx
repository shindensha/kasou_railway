// 地図表示（MapLibre、T-103）。出典は常に表示し、隠せないようにする（MAP-003）。
// 線路モードでは線形の下書き（T-105）を重ねて描き、クリックした位置を知らせる。
// trace: T-103, T-105
import { useEffect, useRef, useState } from "react";
import {
  AttributionControl,
  Map as MlMap,
  Marker,
  NavigationControl,
  ScaleControl,
  setWorkerUrl,
} from "maplibre-gl";
import type { GeoJSONSource, StyleSpecification } from "maplibre-gl";
import type {
  candidatesGeoJson,
  networkGeoJson,
  nodesGeoJson,
  overlayGeoJson,
} from "../track/draft";
import "maplibre-gl/dist/maplibre-gl.css";
// MapLibre 6 は自分の URL（http/https のときだけ）から作業スレッド（Web Worker）の場所を推測する。
// Tauri のページ（tauri://・http://tauri.localhost）では見つからず、GeoJSON（線形の重ね描き）が描かれないため、
// 同梱した作業スレッドのファイルを明示する。
import workerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?url";

try {
  setWorkerUrl(workerUrl);
} catch {
  // テスト環境（maplibre-gl を差し替えたとき）は何もしない
}
import {
  DEFAULT_LAYER,
  JAPAN_BOUNDS,
  JAPAN_VIEW,
  LAYERS,
  gsiBase,
  isWindowsUA,
  tileTemplate,
  type LayerDef,
} from "./layers";

export interface MapViewProps {
  /** 出典の文言（Rust の map_attribution から） */
  attribution: string;
  /** 出典のリンクを押したとき（既定のブラウザで出典ページを開く） */
  onOpenAttribution: () => void;
  /** テスト用：地図本体（WebGL）を作らない */
  headless?: boolean;
  /** 重ねて描く線形の下書き */
  overlay?: Overlay;
  /** 地図をクリックしたとき（経度・緯度）。確定した線路の上なら、その線路と線路上に寄せた点も渡す */
  onMapClick?: (lon: number, lat: number, hit: MapHit | null) => void;
  /** ドラッグで動かせる IP の印（T-105）。locked の印は動かせない */
  ipMarkers?: readonly { lon: number; lat: number; locked: boolean }[];
  onIpDrag?: (index: number, lon: number, lat: number) => void;
  /** 分岐器・平面交差の印 */
  nodes?: ReturnType<typeof nodesGeoJson>;
  /** 確定した線路網（T-111） */
  network?: ReturnType<typeof networkGeoJson>;
  /** ルート候補（T-113） */
  candidates?: ReturnType<typeof candidatesGeoJson>;
  /** 駅エリアの多角形（T-201） */
  areas?: AreasGeoJson;
  /** 信号機・軌道回路の継目（T-207・T-208） */
  signals?: SignalsGeoJson;
  /** 貨物駅の荷役区間・コンテナホームと集配圏（FT-401） */
  facilities?: FacilitiesGeoJson;
  /** 拠点（工場・倉庫・消費地、FT-206） */
  sites?: SitesGeoJson;
  /** 拠点を押したとき（onMapClick がないときだけ） */
  onSiteClick?: (id: number) => void;
  /** 港（FT-212）：港域の形と位置 */
  ports?: PortsGeoJson;
  /** 港を押したとき（onMapClick がないときだけ） */
  onPortClick?: (id: number) => void;
  /** 下絵（FT-207）：工場の輪郭と、切った区画の下書き */
  underlay?: UnderlayGeoJson;
  /** 下絵を押したとき（onMapClick がなく、港・拠点に当たらないとき） */
  onUnderlayClick?: (id: number) => void;
  /** 地図の表示範囲が変わったとき（動かし終わり） */
  onViewChange?: (v: MapViewRange) => void;
  /** この位置・拡大率へ移す（key が変わるたび。一覧で港・拠点を選んだときなど） */
  focus?: { lon: number; lat: number; zoom: number; key: number } | null;
}

/** 地図の表示範囲 */
export interface MapViewRange {
  west: number;
  south: number;
  east: number;
  north: number;
  zoom: number;
}

/** 下絵：kind は第1候補の区分（なければ ""）、part は切った区画の下書き */
export interface UnderlayGeoJson {
  type: "FeatureCollection";
  features: {
    type: "Feature";
    properties: { id: number; kind: string; adopted: boolean; selected: boolean; part: boolean };
    geometry: { type: "Polygon"; coordinates: [number, number][][] };
  }[];
}

/** 港：港域（Polygon / MultiPolygon）と位置（Point）。size は規模（1〜4）、enabled は有効 */
export interface PortsGeoJson {
  type: "FeatureCollection";
  features: {
    type: "Feature";
    properties: { id: number; size: number; enabled: boolean; selected: boolean };
    geometry: { type: string; coordinates: unknown };
  }[];
}

/** 拠点の形（多角形）と点。kind は種類の区分（raw・processor・warehouse・consumer・city） */
export interface SitesGeoJson {
  type: "FeatureCollection";
  features: {
    type: "Feature";
    properties: { id: number; kind: string; selected: boolean; name: string };
    geometry:
      | { type: "Polygon"; coordinates: [number, number][][] }
      | { type: "Point"; coordinates: [number, number] };
  }[];
}

/** 拠点の区分ごとの色 */
export const SITE_COLORS: Record<string, string> = {
  raw: "#8d6e63",
  processor: "#c0392b",
  warehouse: "#2471a3",
  consumer: "#7f8c8d",
  city: "#27ae60",
};

const SITE_COLOR_EXPR = [
  "match",
  ["get", "kind"],
  ...Object.entries(SITE_COLORS).flat(),
  "#555555",
] as unknown as string;

/** 信号機（kind：home・starting・block・shunt…、selected）と継目（kind：joint）の点 */
export interface SignalsGeoJson {
  type: "FeatureCollection";
  features: {
    type: "Feature";
    properties: { id: number; kind: string; selected: boolean; name: string };
    geometry: { type: "Point"; coordinates: [number, number] };
  }[];
}

/** 荷役区間・コンテナホームの線と、集配圏の円（FT-401） */
export interface FacilitiesGeoJson {
  type: "FeatureCollection";
  features: {
    type: "Feature";
    properties: { kind: "spot" | "dock" | "catchment"; name: string };
    geometry:
      | { type: "LineString"; coordinates: [number, number][] }
      | { type: "Polygon"; coordinates: [number, number][][] };
  }[];
}

/** 駅エリアの多角形（selected：選んだ駅、draft：描いている途中） */
export interface AreasGeoJson {
  type: "FeatureCollection";
  features: {
    type: "Feature";
    properties: { id: number; selected: boolean; draft: boolean };
    geometry: { type: "Polygon"; coordinates: [number, number][][] };
  }[];
}

export type Overlay = ReturnType<typeof overlayGeoJson>;

/** クリックした所にある確定した線路と、線路上に寄せた点 */
export interface MapHit {
  segment: number;
  lon: number;
  lat: number;
}

/** 画面上の点 p に最も近い、折れ線上の点（画面座標）。 */
export function nearestOnPolyline(
  p: [number, number],
  pts: readonly [number, number][],
): [number, number] | null {
  let best: [number, number] | null = null;
  let bd = Infinity;
  for (let i = 0; i + 1 < pts.length; i++) {
    const a = pts[i] as [number, number];
    const b = pts[i + 1] as [number, number];
    const dx = b[0] - a[0];
    const dy = b[1] - a[1];
    const l2 = dx * dx + dy * dy;
    const t = l2 > 0 ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2)) : 0;
    const q: [number, number] = [a[0] + t * dx, a[1] + t * dy];
    const d = Math.hypot(q[0] - p[0], q[1] - p[1]);
    if (d < bd) {
      bd = d;
      best = q;
    }
  }
  return best;
}

const OVERLAY_IDS = ["tangents", "line", "ips"] as const;

function addOverlayLayers(m: MlMap) {
  const empty = { type: "FeatureCollection" as const, features: [] };
  // 駅エリア（T-201。線路網より下に描く）
  m.addSource("st-area", { type: "geojson", data: empty });
  m.addLayer({
    id: "st-area-fill",
    type: "fill",
    source: "st-area",
    paint: {
      "fill-color": ["case", ["get", "draft"], "#e67e22", "#2e86c1"],
      "fill-opacity": ["case", ["get", "selected"], 0.22, 0.1],
    },
  });
  m.addLayer({
    id: "st-area-line",
    type: "line",
    source: "st-area",
    paint: {
      "line-color": ["case", ["get", "draft"], "#e67e22", "#2e86c1"],
      "line-width": ["case", ["get", "selected"], 3, 1.5],
      "line-dasharray": [2, 1],
    },
  });
  // 下絵（FT-207。拠点より下に薄く描く。候補がある下絵は種類の色で縁取り、採用済みは点線）
  m.addSource("underlay", { type: "geojson", data: empty });
  m.addLayer({
    id: "underlay-fill",
    type: "fill",
    source: "underlay",
    paint: {
      "fill-color": ["case", ["get", "part"], "#e67e22", "#9e9e9e"],
      "fill-opacity": ["case", ["get", "part"], 0.3, ["get", "selected"], 0.3, 0.08],
    },
  });
  m.addLayer({
    id: "underlay-line",
    type: "line",
    source: "underlay",
    paint: {
      "line-color": [
        "case",
        ["get", "part"],
        "#e67e22",
        ["==", ["get", "kind"], ""],
        "#9e9e9e",
        SITE_COLOR_EXPR,
      ],
      "line-width": ["case", ["get", "selected"], 3, ["get", "part"], 2, 1.2],
      "line-dasharray": ["case", ["get", "adopted"], ["literal", [2, 2]], ["literal", [1, 0]]],
    },
  });
  // 拠点（FT-206。線路網より下に描く）
  m.addSource("site", { type: "geojson", data: empty });
  m.addLayer({
    id: "site-fill",
    type: "fill",
    source: "site",
    filter: ["==", ["geometry-type"], "Polygon"],
    paint: {
      "fill-color": SITE_COLOR_EXPR,
      "fill-opacity": ["case", ["get", "selected"], 0.45, 0.25],
    },
  });
  m.addLayer({
    id: "site-line",
    type: "line",
    source: "site",
    filter: ["==", ["geometry-type"], "Polygon"],
    paint: {
      "line-color": SITE_COLOR_EXPR,
      "line-width": ["case", ["get", "selected"], 3, 1.5],
    },
  });
  m.addLayer({
    id: "site-point",
    type: "circle",
    source: "site",
    filter: ["==", ["geometry-type"], "Point"],
    paint: {
      "circle-radius": ["case", ["get", "selected"], 9, 6],
      "circle-color": SITE_COLOR_EXPR,
      "circle-stroke-color": ["case", ["get", "selected"], "#e67e22", "#ffffff"],
      "circle-stroke-width": 2,
    },
  });
  // 港（FT-212）：港域と錨の代わりの丸（大きさ＝規模、無効は薄く）
  m.addSource("port", { type: "geojson", data: empty });
  m.addLayer({
    id: "port-fill",
    type: "fill",
    source: "port",
    filter: ["!=", ["geometry-type"], "Point"],
    paint: {
      "fill-color": "#1f4e79",
      "fill-opacity": ["case", ["get", "selected"], 0.25, ["get", "enabled"], 0.12, 0.05],
    },
  });
  m.addLayer({
    id: "port-line",
    type: "line",
    source: "port",
    filter: ["!=", ["geometry-type"], "Point"],
    paint: { "line-color": "#1f4e79", "line-width": 1, "line-dasharray": [2, 2] },
  });
  m.addLayer({
    id: "port-point",
    type: "circle",
    source: "port",
    filter: ["==", ["geometry-type"], "Point"],
    paint: {
      "circle-radius": ["+", 4, ["*", 2, ["get", "size"]]],
      "circle-color": "#1f4e79",
      "circle-opacity": ["case", ["get", "enabled"], 1, 0.35],
      "circle-stroke-color": ["case", ["get", "selected"], "#e67e22", "#ffffff"],
      "circle-stroke-width": ["case", ["get", "selected"], 3, 2],
    },
  });
  // 確定した線路網（下書きより下に描く）
  m.addSource("net", { type: "geojson", data: empty });
  m.addSource("cand", { type: "geojson", data: empty });
  m.addLayer({
    id: "cand-line",
    type: "line",
    source: "cand",
    layout: { "line-cap": "round", "line-join": "round" },
    paint: {
      "line-color": ["get", "color"],
      "line-width": ["case", ["get", "selected"], 5, 3],
      "line-opacity": ["case", ["get", "selected"], 1, 0.6],
    },
  });
  m.addLayer({
    id: "net-line",
    type: "line",
    source: "net",
    layout: { "line-cap": "round", "line-join": "round" },
    paint: {
      "line-color": ["get", "color"],
      "line-width": ["case", ["get", "selected"], 6, ["get", "parallel"], 2, 3],
    },
  });
  // 貨物駅の荷役区間・コンテナホーム（線路に重ねる太い帯）と、集配圏（FT-401）
  m.addSource("fac", { type: "geojson", data: empty });
  m.addLayer({
    id: "fac-catchment",
    type: "fill",
    source: "fac",
    filter: ["==", ["get", "kind"], "catchment"],
    paint: { "fill-color": "#16a085", "fill-opacity": 0.08, "fill-outline-color": "#16a085" },
  });
  m.addLayer({
    id: "fac-line",
    type: "line",
    source: "fac",
    filter: ["!=", ["get", "kind"], "catchment"],
    layout: { "line-cap": "butt" },
    paint: {
      "line-color": ["case", ["==", ["get", "kind"], "spot"], "#e67e22", "#16a085"],
      "line-width": 10,
      "line-opacity": 0.45,
    },
  });
  // 信号機・継目（T-207・T-208。線路網の上、分岐器の印の下に描く）
  m.addSource("sig", { type: "geojson", data: empty });
  m.addLayer({
    id: "sig-joint",
    type: "circle",
    source: "sig",
    minzoom: 12,
    filter: ["==", ["get", "kind"], "joint"],
    paint: {
      "circle-radius": 2.5,
      "circle-color": "#ffffff",
      "circle-stroke-color": "#555",
      "circle-stroke-width": 1,
    },
  });
  m.addLayer({
    id: "sig-signal",
    type: "circle",
    source: "sig",
    minzoom: 10,
    filter: ["!=", ["get", "kind"], "joint"],
    paint: {
      "circle-radius": ["case", ["get", "selected"], 7, 4.5],
      "circle-color": [
        "match",
        ["get", "kind"],
        "home",
        "#c0392b",
        "starting",
        "#27ae60",
        "block",
        "#2471a3",
        "shunt",
        "#7f8c8d",
        "#8e44ad",
      ],
      "circle-stroke-color": ["case", ["get", "selected"], "#e67e22", "#ffffff"],
      "circle-stroke-width": ["case", ["get", "selected"], 3, 1.5],
    },
  });
  m.addSource("net-nodes", { type: "geojson", data: empty });
  m.addLayer({
    id: "net-nodes",
    type: "circle",
    source: "net-nodes",
    paint: {
      "circle-radius": 4,
      "circle-color": ["case", ["==", ["get", "kind"], "switch"], "#f1c40f", "#8e44ad"],
      "circle-stroke-color": "#333",
      "circle-stroke-width": 1,
    },
  });
  for (const id of OVERLAY_IDS) m.addSource(`ov-${id}`, { type: "geojson", data: empty });
  m.addLayer({
    id: "ov-tangents",
    type: "line",
    source: "ov-tangents",
    paint: {
      "line-color": "#6b7785",
      "line-width": 1,
      "line-dasharray": [3, 3],
    },
  });
  m.addLayer({
    id: "ov-line",
    type: "line",
    source: "ov-line",
    layout: { "line-cap": "round", "line-join": "round" },
    paint: { "line-color": "#c0392b", "line-width": 3 },
  });
  m.addLayer({
    id: "ov-ips",
    type: "circle",
    source: "ov-ips",
    paint: {
      "circle-radius": 5,
      "circle-color": "#ffffff",
      "circle-stroke-color": "#1f4e79",
      "circle-stroke-width": 2,
    },
  });
}

function setOverlay(m: MlMap, ov: Overlay | undefined) {
  for (const id of OVERLAY_IDS) {
    const src = m.getSource(`ov-${id}`) as GeoJSONSource | undefined;
    src?.setData(ov ? ov[id] : { type: "FeatureCollection", features: [] });
  }
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function buildStyle(base: string, attribution: string): StyleSpecification {
  const sources: StyleSpecification["sources"] = {};
  const layers: StyleSpecification["layers"] = [
    { id: "bg", type: "background", paint: { "background-color": "#eef1f4" } },
  ];
  for (const l of LAYERS) {
    sources[l.id] = {
      type: "raster",
      tiles: [tileTemplate(base, l.id)],
      tileSize: 256,
      minzoom: l.minzoom,
      maxzoom: l.maxzoom,
      // 出典は全レイヤ共通の文言（地図表示中は常に表示）。レイヤ固有の追記があれば添える
      attribution: `<a href="#" data-kr-attribution="1">${escapeHtml(attribution)}</a>${l.extra ? `、${escapeHtml(l.extra)}` : ""}`,
    };
    layers.push({
      id: `base-${l.id}`,
      type: "raster",
      source: l.id,
      layout: { visibility: l.id === DEFAULT_LAYER ? "visible" : "none" },
    });
  }
  return { version: 8, sources, layers };
}

export function MapView({
  attribution,
  onOpenAttribution,
  headless,
  overlay,
  onMapClick,
  network,
  candidates,
  ipMarkers,
  onIpDrag,
  nodes,
  areas,
  signals,
  facilities,
  sites,
  onSiteClick,
  ports,
  onPortClick,
  underlay,
  onUnderlayClick,
  onViewChange,
  focus,
}: MapViewProps) {
  const el = useRef<HTMLDivElement | null>(null);
  const map = useRef<MlMap | null>(null);
  const [ready, setReady] = useState(false);
  // 地図を作り直さずに最新の値を使うため ref に置く
  const clickRef = useRef(onMapClick);
  clickRef.current = onMapClick;
  const dragRef = useRef(onIpDrag);
  dragRef.current = onIpDrag;
  const siteClickRef = useRef(onSiteClick);
  siteClickRef.current = onSiteClick;
  const portClickRef = useRef(onPortClick);
  portClickRef.current = onPortClick;
  const ulClickRef = useRef(onUnderlayClick);
  ulClickRef.current = onUnderlayClick;
  const viewRef = useRef(onViewChange);
  viewRef.current = onViewChange;
  const markers = useRef<Marker[]>([]);
  const [layer, setLayer] = useState<LayerDef["id"]>(DEFAULT_LAYER);
  const [zoom, setZoom] = useState(JAPAN_VIEW.zoom);
  const [failed, setFailed] = useState<string | null>(null);

  useEffect(() => {
    if (headless || !el.current) return;
    let m: MlMap;
    try {
      m = new MlMap({
        container: el.current,
        style: buildStyle(gsiBase(isWindowsUA(navigator.userAgent)), attribution),
        center: JAPAN_VIEW.center,
        zoom: JAPAN_VIEW.zoom,
        minZoom: 4,
        maxZoom: 18,
        maxBounds: JAPAN_BOUNDS,
        // 既定の出典表示は使わず、畳めない設定のものを付ける
        attributionControl: false,
      });
    } catch (e) {
      // WebGL が使えない環境など。出典と案内だけは表示する
      setFailed(e instanceof Error ? e.message : String(e));
      return;
    }
    m.addControl(new AttributionControl({ compact: false }), "bottom-right");
    m.addControl(new NavigationControl({ showCompass: false }), "top-right");
    m.addControl(new ScaleControl({ unit: "metric" }), "bottom-left");
    m.on("zoomend", () => setZoom(m.getZoom()));
    const reportView = () => {
      const b = m.getBounds();
      viewRef.current?.({
        west: b.getWest(),
        south: b.getSouth(),
        east: b.getEast(),
        north: b.getNorth(),
        zoom: m.getZoom(),
      });
    };
    m.on("moveend", reportView);
    // タイルが届かなくても（通信できない環境など）重ね描きできるよう、スタイルの読み込みだけを待つ
    const onStyle = () => {
      if (!m.getSource("ov-line")) addOverlayLayers(m);
      setReady(true);
      reportView();
    };
    if (m.isStyleLoaded()) onStyle();
    else m.once("style.load", onStyle);
    m.on("click", (ev) => {
      // 確定した線路の上（6px 以内）なら、その線路と、線路上に寄せた点
      const { x, y } = ev.point;
      let hit: MapHit | null = null;
      const f = m.getLayer("net-line")
        ? m.queryRenderedFeatures(
            [
              [x - 6, y - 6],
              [x + 6, y + 6],
            ],
            { layers: ["net-line"] },
          )[0]
        : undefined;
      if (f && f.geometry.type === "LineString") {
        const pts = (f.geometry.coordinates as [number, number][]).map((c) => {
          const q = m.project(c);
          return [q.x, q.y] as [number, number];
        });
        const q = nearestOnPolyline([x, y], pts);
        if (q) {
          const ll = m.unproject(q);
          hit = { segment: Number(f.properties?.id), lon: ll.lng, lat: ll.lat };
        }
      }
      if (!clickRef.current && portClickRef.current && m.getLayer("port-point")) {
        const p = m.queryRenderedFeatures(
          [
            [x - 6, y - 6],
            [x + 6, y + 6],
          ],
          { layers: ["port-point"] },
        )[0];
        if (p) {
          portClickRef.current(Number(p.properties?.id));
          return;
        }
      }
      if (!clickRef.current && siteClickRef.current && m.getLayer("site-fill")) {
        const s = m.queryRenderedFeatures(
          [
            [x - 4, y - 4],
            [x + 4, y + 4],
          ],
          { layers: ["site-point", "site-fill"] },
        )[0];
        if (s) {
          siteClickRef.current(Number(s.properties?.id));
          return;
        }
      }
      if (!clickRef.current && portClickRef.current && m.getLayer("port-fill")) {
        const p = m.queryRenderedFeatures(
          [
            [x - 4, y - 4],
            [x + 4, y + 4],
          ],
          { layers: ["port-fill"] },
        )[0];
        if (p) {
          portClickRef.current(Number(p.properties?.id));
          return;
        }
      }
      if (!clickRef.current && ulClickRef.current && m.getLayer("underlay-fill")) {
        // 入れ子は内側（小さい方）を選べるよう、上に描かれた先頭要素を取る
        const u = m
          .queryRenderedFeatures(
            [
              [x - 2, y - 2],
              [x + 2, y + 2],
            ],
            { layers: ["underlay-fill"] },
          )
          .filter((f) => !f.properties?.part);
        const hitU = u.at(0);
        if (hitU) {
          ulClickRef.current(Number(hitU.properties?.id));
          return;
        }
      }
      if (!clickRef.current && (siteClickRef.current || portClickRef.current)) return;
      clickRef.current?.(ev.lngLat.lng, ev.lngLat.lat, hit);
    });
    map.current = m;
    return () => {
      setReady(false);
      m.remove();
      map.current = null;
    };
  }, [attribution, headless]);

  useEffect(() => {
    const m = map.current;
    if (!m) return;
    const apply = () => {
      for (const l of LAYERS)
        m.setLayoutProperty(`base-${l.id}`, "visibility", l.id === layer ? "visible" : "none");
    };
    if (m.isStyleLoaded()) {
      apply();
      return;
    }
    m.once("load", apply);
    return () => {
      m.off("load", apply);
    };
  }, [layer]);

  useEffect(() => {
    if (ready && map.current) setOverlay(map.current, overlay);
  }, [ready, overlay]);

  useEffect(() => {
    const src = ready ? (map.current?.getSource("net") as GeoJSONSource | undefined) : undefined;
    src?.setData(network ?? { type: "FeatureCollection", features: [] });
  }, [ready, network]);

  useEffect(() => {
    const src = ready
      ? (map.current?.getSource("net-nodes") as GeoJSONSource | undefined)
      : undefined;
    src?.setData(nodes ?? { type: "FeatureCollection", features: [] });
  }, [ready, nodes]);

  useEffect(() => {
    const src = ready
      ? (map.current?.getSource("st-area") as GeoJSONSource | undefined)
      : undefined;
    src?.setData(areas ?? { type: "FeatureCollection", features: [] });
  }, [ready, areas]);
  useEffect(() => {
    const src = ready ? (map.current?.getSource("sig") as GeoJSONSource | undefined) : undefined;
    src?.setData(signals ?? { type: "FeatureCollection", features: [] });
  }, [ready, signals]);
  useEffect(() => {
    const src = ready ? (map.current?.getSource("fac") as GeoJSONSource | undefined) : undefined;
    src?.setData(facilities ?? { type: "FeatureCollection", features: [] });
  }, [ready, facilities]);
  useEffect(() => {
    const src = ready ? (map.current?.getSource("site") as GeoJSONSource | undefined) : undefined;
    src?.setData((sites ?? { type: "FeatureCollection", features: [] }) as never);
  }, [ready, sites]);
  const focusKey = focus?.key;
  useEffect(() => {
    if (ready && focus && map.current) {
      map.current.jumpTo({ center: [focus.lon, focus.lat], zoom: focus.zoom });
    }
    // key が変わったときだけ移す
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready, focusKey]);
  useEffect(() => {
    const src = ready
      ? (map.current?.getSource("underlay") as GeoJSONSource | undefined)
      : undefined;
    src?.setData((underlay ?? { type: "FeatureCollection", features: [] }) as never);
  }, [ready, underlay]);
  useEffect(() => {
    const src = ready ? (map.current?.getSource("port") as GeoJSONSource | undefined) : undefined;
    src?.setData((ports ?? { type: "FeatureCollection", features: [] }) as never);
  }, [ready, ports]);

  // IP の印（ドラッグで動かす）。数が変わったら作り直し、それ以外は位置だけ合わせる
  useEffect(() => {
    const m = map.current;
    if (!ready || !m) return;
    const want = ipMarkers ?? [];
    if (markers.current.length !== want.length) {
      markers.current.forEach((mk) => mk.remove());
      markers.current = want.map((p, i) => {
        const div = document.createElement("div");
        div.className = "kr-ip-marker";
        div.textContent = String(i + 1);
        div.title = p.locked
          ? "ほかの線路とつながっているので動かせません"
          : "ドラッグで動かせます";
        const mk = new Marker({ element: div, draggable: !p.locked })
          .setLngLat([p.lon, p.lat])
          .addTo(m);
        mk.on("dragend", () => {
          const ll = mk.getLngLat();
          dragRef.current?.(i, ll.lng, ll.lat);
        });
        return mk;
      });
    } else {
      want.forEach((p, i) => {
        const mk = markers.current[i];
        mk?.setLngLat([p.lon, p.lat]);
        mk?.setDraggable(!p.locked);
        mk?.getElement().classList.toggle("is-locked", p.locked);
      });
    }
  }, [ready, ipMarkers]);
  useEffect(
    () => () => {
      markers.current.forEach((mk) => mk.remove());
      markers.current = [];
    },
    [],
  );

  useEffect(() => {
    const src = ready ? (map.current?.getSource("cand") as GeoJSONSource | undefined) : undefined;
    src?.setData(candidates ?? { type: "FeatureCollection", features: [] });
  }, [ready, candidates]);

  useEffect(() => {
    if (ready && map.current)
      map.current.getCanvas().style.cursor = onMapClick
        ? "crosshair"
        : onSiteClick
          ? "pointer"
          : "";
  }, [ready, onMapClick, onSiteClick]);

  // 出典リンクはアプリ内で開かず、Rust 経由で既定のブラウザに渡す
  const onClick = (e: React.MouseEvent) => {
    // MapLibre の出典表示は独自の属性を消すので、その中のリンクも対象にする
    const a = (e.target as HTMLElement).closest(
      "a[data-kr-attribution], .maplibregl-ctrl-attrib a",
    );
    if (a) {
      e.preventDefault();
      onOpenAttribution();
    }
  };

  return (
    <div className="kr-map-wrap" onClick={onClick}>
      <div ref={el} className="kr-map" data-testid="map" />
      {failed ? (
        <div className="placeholder" role="alert">
          <div>
            <strong>地図を表示できません</strong>
            <p>この環境では地図の描画（WebGL）が使えません。（{failed}）</p>
          </div>
        </div>
      ) : null}
      <div className="kr-map-layers" role="radiogroup" aria-label="地図の種類">
        {LAYERS.map((l) => (
          <button
            key={l.id}
            type="button"
            role="radio"
            aria-checked={l.id === layer}
            className={l.id === layer ? "is-active" : undefined}
            onClick={() => setLayer(l.id)}
          >
            {l.label}
          </button>
        ))}
      </div>
      {/* 出典は MapLibre の出典欄（右下・畳めない）に出す。地図を描画できなかったときは、ここに出す */}
      <div className="kr-map-attribution" data-testid="map-attribution">
        {failed ? (
          <a href="#" data-kr-attribution="1">
            {attribution}
          </a>
        ) : (
          <span className="kr-muted">拡大率 {zoom.toFixed(1)}</span>
        )}
      </div>
    </div>
  );
}

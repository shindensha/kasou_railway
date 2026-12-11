// 地図表示（MapLibre、T-103）。出典は常に表示し、隠せないようにする（MAP-003）。
// 線路モードでは線形の下書き（T-105）を重ねて描き、クリックした位置を知らせる。
// trace: T-103, T-105
import { useEffect, useRef, useState } from "react";
import { AttributionControl, Map as MlMap, NavigationControl, ScaleControl, setWorkerUrl } from "maplibre-gl";
import type { GeoJSONSource, StyleSpecification } from "maplibre-gl";
import type { candidatesGeoJson, networkGeoJson, overlayGeoJson } from "../track/draft";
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
import { DEFAULT_LAYER, JAPAN_BOUNDS, JAPAN_VIEW, LAYERS, gsiBase, isWindowsUA, tileTemplate, type LayerDef } from "./layers";

export interface MapViewProps {
  /** 出典の文言（Rust の map_attribution から） */
  attribution: string;
  /** 出典のリンクを押したとき（既定のブラウザで出典ページを開く） */
  onOpenAttribution: () => void;
  /** テスト用：地図本体（WebGL）を作らない */
  headless?: boolean;
  /** 重ねて描く線形の下書き */
  overlay?: Overlay;
  /** 地図をクリックしたとき（経度・緯度） */
  onMapClick?: (lon: number, lat: number) => void;
  /** 確定した線路網（T-111） */
  network?: ReturnType<typeof networkGeoJson>;
  /** ルート候補（T-113） */
  candidates?: ReturnType<typeof candidatesGeoJson>;
}

export type Overlay = ReturnType<typeof overlayGeoJson>;

const OVERLAY_IDS = ["tangents", "line", "ips"] as const;

function addOverlayLayers(m: MlMap) {
  const empty = { type: "FeatureCollection" as const, features: [] };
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
    paint: { "line-color": "#1f4e79", "line-width": ["case", ["get", "parallel"], 2, 3] },
  });
  for (const id of OVERLAY_IDS) m.addSource(`ov-${id}`, { type: "geojson", data: empty });
  m.addLayer({
    id: "ov-tangents",
    type: "line",
    source: "ov-tangents",
    paint: { "line-color": "#6b7785", "line-width": 1, "line-dasharray": [3, 3] },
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
    paint: { "circle-radius": 5, "circle-color": "#ffffff", "circle-stroke-color": "#1f4e79", "circle-stroke-width": 2 },
  });
}

function setOverlay(m: MlMap, ov: Overlay | undefined) {
  for (const id of OVERLAY_IDS) {
    const src = m.getSource(`ov-${id}`) as GeoJSONSource | undefined;
    src?.setData(ov ? ov[id] : { type: "FeatureCollection", features: [] });
  }
}

function escapeHtml(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

export function buildStyle(base: string, attribution: string): StyleSpecification {
  const sources: StyleSpecification["sources"] = {};
  const layers: StyleSpecification["layers"] = [{ id: "bg", type: "background", paint: { "background-color": "#eef1f4" } }];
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

export function MapView({ attribution, onOpenAttribution, headless, overlay, onMapClick, network, candidates }: MapViewProps) {
  const el = useRef<HTMLDivElement | null>(null);
  const map = useRef<MlMap | null>(null);
  const [ready, setReady] = useState(false);
  // 地図を作り直さずに最新の値を使うため ref に置く
  const clickRef = useRef(onMapClick);
  clickRef.current = onMapClick;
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
    // タイルが届かなくても（通信できない環境など）重ね描きできるよう、スタイルの読み込みだけを待つ
    const onStyle = () => {
      if (!m.getSource("ov-line")) addOverlayLayers(m);
      setReady(true);
    };
    if (m.isStyleLoaded()) onStyle();
    else m.once("style.load", onStyle);
    m.on("click", (ev) => clickRef.current?.(ev.lngLat.lng, ev.lngLat.lat));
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
      for (const l of LAYERS) m.setLayoutProperty(`base-${l.id}`, "visibility", l.id === layer ? "visible" : "none");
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
    const src = ready ? (map.current?.getSource("cand") as GeoJSONSource | undefined) : undefined;
    src?.setData(candidates ?? { type: "FeatureCollection", features: [] });
  }, [ready, candidates]);

  useEffect(() => {
    if (ready && map.current) map.current.getCanvas().style.cursor = onMapClick ? "crosshair" : "";
  }, [ready, onMapClick]);

  // 出典リンクはアプリ内で開かず、Rust 経由で既定のブラウザに渡す
  const onClick = (e: React.MouseEvent) => {
    // MapLibre の出典表示は独自の属性を消すので、その中のリンクも対象にする
    const a = (e.target as HTMLElement).closest("a[data-kr-attribution], .maplibregl-ctrl-attrib a");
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

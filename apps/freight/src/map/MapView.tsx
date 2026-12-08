// 地図表示（MapLibre、T-103）。出典は常に表示し、隠せないようにする（MAP-003）。
// trace: T-103
import { useEffect, useRef, useState } from "react";
import { AttributionControl, Map as MlMap, NavigationControl, ScaleControl } from "maplibre-gl";
import type { StyleSpecification } from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import { DEFAULT_LAYER, JAPAN_BOUNDS, JAPAN_VIEW, LAYERS, gsiBase, isWindowsUA, tileTemplate, type LayerDef } from "./layers";

export interface MapViewProps {
  /** 出典の文言（Rust の map_attribution から） */
  attribution: string;
  /** 出典のリンクを押したとき（既定のブラウザで出典ページを開く） */
  onOpenAttribution: () => void;
  /** テスト用：地図本体（WebGL）を作らない */
  headless?: boolean;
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
      // 出典は全レイヤ同じ文言（地図表示中は常に表示）
      attribution: `<a href="#" data-kr-attribution="1">${attribution}</a>`,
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

export function MapView({ attribution, onOpenAttribution, headless }: MapViewProps) {
  const el = useRef<HTMLDivElement | null>(null);
  const map = useRef<MlMap | null>(null);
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
    map.current = m;
    return () => {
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
    if (m.isStyleLoaded()) apply();
    else m.once("load", apply);
  }, [layer]);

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

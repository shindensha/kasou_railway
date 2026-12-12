// 地図のレイヤ定義（03章 §1.1、T-103）。タイルは Rust 側の gsi プロトコルが国土地理院から取得する。
// trace: T-103

export interface LayerDef {
  id: "std" | "pale" | "photo" | "hillshade";
  label: string;
  minzoom: number;
  maxzoom: number;
  /** 共通の出典に加えて表示する文言（そのレイヤを表示しているときだけ） */
  extra?: string;
}

/**
 * 表示するレイヤ。写真・陰影起伏図は、地理院タイル一覧（2026-12 に確認）で共通の出典（「地理院タイル」と一覧への
 * リンク）で足りるとされている。写真のうち沖ノ鳥島付近は GRUS 画像を含むため、写真を表示しているときは
 * 「GRUS画像（© Axelspace）」を添える。
 */
export const LAYERS: readonly LayerDef[] = [
  { id: "pale", label: "淡色地図", minzoom: 5, maxzoom: 18 },
  { id: "std", label: "標準地図", minzoom: 5, maxzoom: 18 },
  {
    id: "photo",
    label: "写真",
    minzoom: 2,
    maxzoom: 18,
    extra: "写真の一部に GRUS画像（© Axelspace）",
  },
  { id: "hillshade", label: "陰影起伏図", minzoom: 2, maxzoom: 16 },
];

export const DEFAULT_LAYER: LayerDef["id"] = "pale";

/**
 * gsi プロトコルの URL の先頭。Tauri はカスタムプロトコルを、Windows（WebView2）では
 * `http://gsi.localhost/`、それ以外では `gsi://localhost/` として見せる。
 */
export function gsiBase(isWindows: boolean): string {
  return isWindows ? "http://gsi.localhost/" : "gsi://localhost/";
}

export function isWindowsUA(ua: string): boolean {
  return /Windows/i.test(ua);
}

/** MapLibre に渡すタイル URL のテンプレート。 */
export function tileTemplate(base: string, layer: LayerDef["id"]): string {
  return `${base}${layer}/{z}/{x}/{y}`;
}

/** 日本全体が収まる初期表示。 */
export const JAPAN_VIEW = {
  center: [137.0, 37.5] as [number, number],
  zoom: 4.6,
};
/** 地図を動かせる範囲（日本の周辺に限る）。 */
export const JAPAN_BOUNDS: [[number, number], [number, number]] = [
  [115.0, 15.0],
  [160.0, 50.0],
];

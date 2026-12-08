// 地図のレイヤ定義（03章 §1.1、T-103）。タイルは Rust 側の gsi プロトコルが国土地理院から取得する。
// trace: T-103

export interface LayerDef {
  id: "std" | "pale";
  label: string;
  minzoom: number;
  maxzoom: number;
}

/**
 * 表示するレイヤ。写真・陰影起伏図（追加提案）は、レイヤごとの出典の追記要否を地理院タイル一覧で
 * 確かめてから足す（03章 §1.1 の注記）。
 */
export const LAYERS: readonly LayerDef[] = [
  { id: "pale", label: "淡色地図", minzoom: 5, maxzoom: 18 },
  { id: "std", label: "標準地図", minzoom: 5, maxzoom: 18 },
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
export const JAPAN_VIEW = { center: [137.0, 37.5] as [number, number], zoom: 4.6 };
/** 地図を動かせる範囲（日本の周辺に限る）。 */
export const JAPAN_BOUNDS: [[number, number], [number, number]] = [
  [115.0, 15.0],
  [160.0, 50.0],
];

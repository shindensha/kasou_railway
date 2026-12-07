import type { ModeDef } from "@kasou/ui-core";

/** ワークスペースのモード（F10 §1）。milestone は実装予定（F19 工程表）。 */
export const MODES: readonly ModeDef[] = [
  { id: "industry", label: "産業マップ", glyph: "工", milestone: "M4" },
  { id: "track", label: "線路", glyph: "線", milestone: "M2" },
  { id: "station", label: "貨物駅", glyph: "駅", milestone: "M3・M5" },
  { id: "stock", label: "車両", glyph: "車", milestone: "M3・M5" },
  { id: "plan", label: "輸送計画", glyph: "計", milestone: "M6" },
  { id: "diagram", label: "ダイヤ", glyph: "図", milestone: "M5・M6" },
  { id: "dispatch", label: "運行・指令", glyph: "令", milestone: "M7" },
  { id: "report", label: "評価", glyph: "評", milestone: "M7" },
];

export const ATTRIBUTION = "出典：国土地理院（地理院タイル）";

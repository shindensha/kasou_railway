// 長い一覧・表の、見えている所だけを描くための計算（T-407）。
// 列車が数百本あるとき、画面の外の行・列まで描き直すと、1本の編集の表示が目標（100 ms）に収まらない。
// trace: T-407
import { useState, type UIEvent } from "react";

/** 描く番号の範囲 [from, to)。前後に `extra` 個ぶん余分に描く。`count` が `all` 以下なら全部。 */
export function visibleRange(
  count: number,
  size: number,
  scroll: number,
  view: number,
  extra: number,
  all: number,
): [number, number] {
  if (count <= all) return [0, count];
  const first = Math.floor(scroll / size) - extra;
  const last = Math.ceil((scroll + view) / size) + extra;
  const from = Math.max(0, Math.min(count, first));
  return [from, Math.max(from, Math.min(count, last))];
}

export type Slot = { index: number } | { gap: number; at: number };

/** 範囲の番号と、いつも描く `keep`（カーソルのある列。フォーカスを失わないため）を、すき間つきで並べる。 */
export function slots(count: number, [from, to]: [number, number], keep: number): Slot[] {
  const ids: number[] = [];
  if (keep >= 0 && keep < from) ids.push(keep);
  for (let i = from; i < to; i++) ids.push(i);
  if (keep >= to && keep < count) ids.push(keep);
  const out: Slot[] = [];
  let next = 0;
  for (const i of ids) {
    if (i > next) out.push({ gap: i - next, at: next });
    out.push({ index: i });
    next = i + 1;
  }
  if (next < count) out.push({ gap: count - next, at: next });
  return out;
}

/** `index` が見えるようにするスクロール位置（見えていればそのまま）。 */
export function scrollFor(index: number, size: number, scroll: number, view: number): number {
  if (view <= 0) return scroll;
  if (index * size < scroll) return index * size;
  if ((index + 1) * size > scroll + view) return (index + 1) * size - view;
  return scroll;
}

/** スクロール位置を持つ。描く範囲が変わる刻み（`size`）ごとにだけ描き直す。 */
export function useScroll(size: number, axis: "x" | "y") {
  const [scroll, setScroll] = useState(0);
  const sync = (v: number) => setScroll(Math.max(0, Math.floor(v / size) * size));
  const onScroll = (e: UIEvent<HTMLElement>) => {
    const v = axis === "x" ? e.currentTarget.scrollLeft : e.currentTarget.scrollTop;
    sync(v);
  };
  return { scroll, onScroll, sync };
}

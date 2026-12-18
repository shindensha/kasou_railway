// trace: FT-207, FT-208, FT-210
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RecipeChoice, UnderlayItem } from "../ipc";

const calls: { edit: unknown[]; bulk: unknown[]; get: number[][] } = {
  edit: [],
  bulk: [],
  get: [],
};
let queryItems: UnderlayItem[] = [];
const sq = (x: number, y: number, d: number): [number, number][] => [
  [x, y],
  [x + d, y],
  [x + d, y + d],
  [x, y + d],
];
const items: UnderlayItem[] = [
  {
    id: 1,
    category: "industrial",
    category_label: "工業用地・工場",
    area_m2: 600_000,
    parent: null,
    children: [2],
    min_zoom: 11,
    hints: [{ recipe: "steel_mill", name: "製鉄所", kind: "processor", strength: 2 }],
    polygon: sq(139.8, 35.5, 0.01),
    complex: false,
    adopted_site: null,
  },
  {
    id: 2,
    category: "industrial",
    category_label: "工業用地・工場",
    area_m2: 20_000,
    parent: 1,
    children: [],
    min_zoom: 13,
    hints: [{ recipe: "electric_furnace", name: "電炉", kind: "processor", strength: 2 }],
    polygon: sq(139.801, 35.501, 0.001),
    complex: false,
    adopted_site: null,
  },
  {
    id: 3,
    category: "warehouse",
    category_label: "倉庫・物流",
    area_m2: 9_600,
    parent: null,
    children: [],
    min_zoom: 14,
    hints: [],
    polygon: sq(139.82, 35.5, 0.001),
    complex: false,
    adopted_site: null,
  },
];

vi.mock("../ipc", async (orig) => {
  const m = await orig<typeof import("../ipc")>();
  return {
    ...m,
    api: {
      ...m.api,
      underlayQuery: vi.fn(async () => ({ items: queryItems, truncated: false, missing: false })),
      underlayGet: vi.fn(async (ids: number[]) => {
        calls.get.push(ids);
        return items.filter((u) => ids.includes(u.id));
      }),
      underlaySplit: vi.fn(async (_id: number, p: [number, number][]) => [
        { polygon: p.slice(0, 3), area_m2: 400_000 },
        { polygon: p.slice(1), area_m2: 200_000 },
      ]),
      underlayBulk: vi.fn(async (a: unknown) => {
        calls.bulk.push(a);
        return items.map((u) => ({
          ...u,
          include: u.hints.length > 0 && u.children.length === 0,
          recipe: u.hints[0]?.recipe ?? null,
          warning: null,
        }));
      }),
      siteEdit: vi.fn(async (e: unknown) => {
        calls.edit.push(e);
        return { sites: [], recipes: [], focus: 9 };
      }),
    },
  };
});

const { useUnderlayTools, underlayGeoJson } = await import("./useUnderlayTools");

const recipes: RecipeChoice[] = [
  {
    id: "steel_mill",
    name: "製鉄所",
    kind: "processor",
    kind_label: "加工工場",
    industry: "鉄鋼",
    capacity_t_m2_day: 0.004,
  },
  {
    id: "electric_furnace",
    name: "電炉",
    kind: "processor",
    kind_label: "加工工場",
    industry: "鉄鋼",
    capacity_t_m2_day: 0.003,
  },
  {
    id: "warehouse",
    name: "倉庫・物流センター",
    kind: "warehouse",
    kind_label: "倉庫",
    industry: "倉庫",
    capacity_t_m2_day: 0,
  },
  {
    id: "city",
    name: "消費地（都市）",
    kind: "city",
    kind_label: "消費地",
    industry: "都市",
    capacity_t_m2_day: 0,
  },
];

let tools: ReturnType<typeof useUnderlayTools> | null = null;
function Host() {
  tools = useUnderlayTools({
    active: true,
    hasProject: true,
    recipes,
    rev: 0,
    onAdopted: () => undefined,
    onSelect: () => undefined,
  });
  return (
    <>
      {tools.adoptPanel}
      {tools.bulkPanel}
    </>
  );
}

async function loaded() {
  render(<Host />);
  await act(async () => {
    tools!.map.onViewChange!({ west: 139, south: 35, east: 140, north: 36, zoom: 15 });
    await new Promise((r) => setTimeout(r, 300));
  });
  await waitFor(() => expect(tools!.map.underlay!.features.length).toBe(3));
}

beforeEach(() => {
  calls.edit = [];
  calls.bulk = [];
  calls.get = [];
  queryItems = items;
});
afterEach(cleanup);

describe("下絵", () => {
  it("大きい順に描き（内側が上）、切った区画を下書きで出す", () => {
    const g = underlayGeoJson(items, 2, [{ polygon: sq(0, 0, 1) }]);
    expect(g.features.map((f) => f.properties.id)).toEqual([1, 2, 3, -1]);
    expect(g.features[1]!.properties).toMatchObject({
      kind: "processor",
      selected: true,
      part: false,
    });
    expect(g.features[2]!.properties.kind).toBe("");
    expect(g.features[3]!.properties.part).toBe(true);
  });

  it("押すと採用パネル（面積・候補・能力）→ 採用", async () => {
    await loaded();
    act(() => tools!.map.onUnderlayClick!(1));
    expect(screen.getByTestId("underlay-area").textContent).toContain("600,000 m²");
    expect(screen.getByTestId("underlay-hints").textContent).toBe("① 製鉄所（強い）");
    expect(screen.getByTestId("underlay-capacity").textContent).toContain("2,400 t/日");
    // 消費地は採用の種類にない
    expect(screen.getByLabelText("採用する種類").textContent).not.toContain("消費地");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "採用" })));
    expect(calls.edit[0]).toEqual({
      op: "adopt",
      items: [{ underlay: 1, recipe: "steel_mill", name: "", polygon: null, capacity_factor: 1 }],
    });
  });

  it("分割して区画ごとに採用（区画の面積の合計を表示）", async () => {
    await loaded();
    act(() => tools!.map.onUnderlayClick!(1));
    fireEvent.click(screen.getByRole("button", { name: "分割して採用" }));
    expect(screen.getByTestId("underlay-knife")).toBeTruthy();
    act(() => {
      tools!.map.onMapClick!(139.805, 35.49, null);
    });
    act(() => {
      tools!.map.onMapClick!(139.805, 35.52, null);
    });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "切る" })));
    expect(screen.getByTestId("underlay-parts-total").textContent).toContain(
      "600,000 m²（60.0 ha）（下絵 600,000 m²",
    );
    fireEvent.change(screen.getByLabelText("区画2の種類"), {
      target: { value: "electric_furnace" },
    });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "区画ごとに採用" })));
    const e = calls.edit[0] as { items: { recipe: string; polygon: unknown }[] };
    expect(e.items.map((i) => i.recipe)).toEqual(["steel_mill", "electric_furnace"]);
    expect(e.items.every((i) => Array.isArray(i.polygon))).toBe(true);
  });

  it("範囲の一覧で除外・種類を変えた結果どおりに採用する", async () => {
    await loaded();
    fireEvent.click(screen.getByRole("button", { name: "範囲を描く" }));
    for (const [x, y] of [
      [139.7, 35.4],
      [139.9, 35.4],
      [139.9, 35.6],
    ] as const)
      act(() => {
        tools!.map.onMapClick!(x, y, null);
      });
    await act(async () =>
      fireEvent.click(screen.getByRole("button", { name: "候補を一覧にする" })),
    );
    const table = screen.getByTestId("underlay-bulk");
    expect(table.querySelectorAll("tbody tr")).toHaveLength(3);
    // 既定：内側に区画がある敷地と候補なしは含めない → 電炉だけ
    expect((screen.getByLabelText("下絵1を含める") as HTMLInputElement).checked).toBe(false);
    expect((screen.getByLabelText("下絵2を含める") as HTMLInputElement).checked).toBe(true);
    // 候補なしの倉庫に種類を付けて含める、電炉は製鉄所に変える
    fireEvent.change(screen.getByLabelText("下絵3の種類"), { target: { value: "warehouse" } });
    fireEvent.click(screen.getByLabelText("下絵3を含める"));
    fireEvent.change(screen.getByLabelText("下絵2の種類"), { target: { value: "steel_mill" } });
    await act(async () =>
      fireEvent.click(screen.getByRole("button", { name: "まとめて採用（2）" })),
    );
    expect(calls.edit[0]).toEqual({
      op: "adopt",
      items: [
        { underlay: 2, recipe: "steel_mill", capacity_factor: 1 },
        { underlay: 3, recipe: "warehouse", capacity_factor: 1 },
      ],
    });
  });

  it("倍率の不正値を黙って 1 にせず、さらに切るで区画の種類を引き継ぐ", async () => {
    await loaded();
    act(() => tools!.map.onUnderlayClick!(1));
    fireEvent.change(screen.getByLabelText("採用する倍率"), { target: { value: "0" } });
    expect(screen.getByTestId("underlay-capacity").textContent).toBe("―");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "採用" })));
    expect(calls.edit[0]).toEqual({
      op: "adopt",
      items: [{ underlay: 1, recipe: "steel_mill", name: "", polygon: null, capacity_factor: 0 }],
    });
    // さらに切る：区画2を電炉に変えてから切ると、新しい2区画も電炉を引き継ぐ
    act(() => tools!.map.onUnderlayClick!(1));
    fireEvent.click(screen.getByRole("button", { name: "分割して採用" }));
    act(() => {
      tools!.map.onMapClick!(139.805, 35.49, null);
    });
    act(() => {
      tools!.map.onMapClick!(139.805, 35.52, null);
    });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "切る" })));
    fireEvent.change(screen.getByLabelText("区画2の種類"), {
      target: { value: "electric_furnace" },
    });
    fireEvent.click(screen.getAllByRole("button", { name: "さらに切る" })[1]!);
    act(() => {
      tools!.map.onMapClick!(139.79, 35.505, null);
    });
    act(() => {
      tools!.map.onMapClick!(139.82, 35.505, null);
    });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "切る" })));
    expect((screen.getByLabelText("区画2の種類") as HTMLSelectElement).value).toBe(
      "electric_furnace",
    );
    expect((screen.getByLabelText("区画3の種類") as HTMLSelectElement).value).toBe(
      "electric_furnace",
    );
  });

  it("引いた表示で子が見えていなくても内側の区画を補完取得して採用できる", async () => {
    queryItems = [items[0]!];
    render(<Host />);
    await act(async () => {
      tools!.map.onViewChange!({ west: 139, south: 35, east: 140, north: 36, zoom: 12 });
      await new Promise((r) => setTimeout(r, 300));
    });
    await waitFor(() => expect(tools!.map.underlay!.features.length).toBe(1));
    act(() => tools!.map.onUnderlayClick!(1));
    await act(async () =>
      fireEvent.click(screen.getByRole("button", { name: "内側の区画を個別に採用（1）" })),
    );
    expect(calls.get).toEqual([[2]]);
    expect(calls.edit[0]).toEqual({
      op: "adopt",
      items: [{ underlay: 2, recipe: "electric_furnace", capacity_factor: 1 }],
    });
  });
});

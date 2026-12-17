// trace: FT-206, FT-209, FT-211
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RecipeChoice, SiteDetail, SiteView } from "../ipc";
import { fmtArea, polygonArea } from "./geom";
import { SiteDetailPanel } from "./SiteDetailPanel";
import { SiteInspector, capacityText, sitesGeoJson } from "./useIndustryWorkspace";

afterEach(cleanup);

const recipes: RecipeChoice[] = [
  {
    id: "cement_plant",
    name: "セメント工場",
    kind: "processor",
    kind_label: "加工工場",
    industry: "窯業",
    capacity_t_m2_day: 0.004,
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

const poly: [number, number][] = [
  [139.0, 35.0],
  [139.01, 35.0],
  [139.01, 35.01],
  [139.0, 35.01],
];

const site: SiteView = {
  id: 1,
  recipe: "cement_plant",
  name: "セメント工場1",
  lon: 139.005,
  lat: 35.005,
  area_m2: 500_000,
  polygon: poly,
  origin: "drawn",
  underlay_key: null,
  capacity_factor: 1,
  storage_floors: 1,
  population: null,
  active: true,
  recipe_name: "セメント工場",
  kind: "processor",
  kind_label: "加工工場",
  capacity: {
    capacity_t_day: 2000,
    storage_t: null,
    inputs: [
      { product: "limestone", name: "石灰石", t_day: 2600, lots_day: 74.3, carriers: ["ホッパ車"] },
    ],
    outputs: [
      { product: "cement", name: "セメント", t_day: 2000, lots_day: 57.1, carriers: ["ホッパ車"] },
    ],
    input_limit_t: 28_400,
    output_limit_t: 14_000,
  },
  warnings: [],
};

describe("産業マップ", () => {
  it("面積は Rust と同じ計算（0.01° 四方、北緯 35°）", () => {
    const a = polygonArea(poly);
    expect(Math.abs(a - 1_109.4 * 913.25) / a).toBeLessThan(0.002);
    expect(polygonArea([...poly, poly[0]!])).toBeCloseTo(a, 6);
    expect(polygonArea(poly.slice(0, 2))).toBe(0);
    expect(fmtArea(38_200)).toBe("38,200 m²（3.8 ha）");
  });

  it("能力の表示と地図の形", () => {
    expect(capacityText(site)).toBe("2,000 t/日");
    const city: SiteView = {
      ...site,
      id: 2,
      polygon: null,
      kind: "city",
      capacity: { ...site.capacity!, capacity_t_day: null },
      population: 200_000,
    };
    expect(capacityText(city)).toBe("200,000 人");
    const g = sitesGeoJson([site, city], 2, null);
    expect(g.features[0]!.geometry.type).toBe("Polygon");
    expect(g.features[1]!.geometry).toEqual({ type: "Point", coordinates: [139.005, 35.005] });
    expect(g.features[1]!.properties.selected).toBe(true);
    // 形を直している拠点は描かない
    expect(sitesGeoJson([site, city], null, 1).features).toHaveLength(1);
  });

  it("属性を直して保存・消す", () => {
    const onSave = vi.fn();
    const onDelete = vi.fn();
    render(
      <SiteInspector
        site={site}
        recipes={recipes}
        busy={false}
        onSave={onSave}
        onReshape={() => undefined}
        onDelete={onDelete}
      />,
    );
    expect(screen.getByTestId("site-capacity").textContent).toBe("2,000 t/日");
    fireEvent.change(screen.getByLabelText("拠点の名前"), { target: { value: "湾岸セメント" } });
    fireEvent.change(screen.getByLabelText("能力の倍率"), { target: { value: "1.5" } });
    fireEvent.click(screen.getByRole("button", { name: "拠点を保存" }));
    expect(onSave).toHaveBeenCalledWith(
      expect.objectContaining({
        recipe: "cement_plant",
        name: "湾岸セメント",
        capacity_factor: 1.5,
        polygon: poly,
        point: null,
        population: null,
      }),
    );
    // 消費地に変えると人口の欄が出る
    fireEvent.change(screen.getByLabelText("拠点の種類"), { target: { value: "city" } });
    expect(screen.getByLabelText("拠点の人口")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "拠点を消す" }));
    expect(onDelete).toHaveBeenCalled();
  });

  it("詳細：能力・入出荷・見通し", () => {
    const d: SiteDetail = {
      ...site,
      stores: [],
      outlook: [0, 1, 2, 3].map((i) => ({
        day: i,
        date: { y: 2027, m: 4, d: i + 1 },
        weekday: (3 + i) % 7,
        holiday: null,
        factor: 1,
        produced_t: 2000,
        ready_t: i >= 3 ? 2000 : 0,
        status: "稼働",
      })),
    };
    render(<SiteDetailPanel detail={d} />);
    expect(screen.getByTestId("detail-capacity").textContent).toContain("2,000 t/日");
    expect(screen.getByLabelText("入荷").textContent).toContain("石灰石");
    expect(screen.getByLabelText("出荷").textContent).toContain("57.1");
    const rows = screen.getByTestId("site-outlook").querySelectorAll("tbody tr");
    expect(rows).toHaveLength(4);
    expect(rows[3]!.textContent).toContain("4/4（日）");
  });
});

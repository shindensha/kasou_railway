// trace: FT-212, FT-213
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PortDetail, PortView } from "../ipc";
import { PortDetailPanel, PortInspector, stripDetail } from "./PortPanels";
import { portsGeoJson } from "./useIndustryWorkspace";

afterEach(cleanup);

const port: PortView = {
  id: 1,
  code: "13001",
  name: "架空湾港",
  kind: "strategic",
  lon: 139.84,
  lat: 35.5,
  area: {
    type: "Polygon",
    coordinates: [
      [
        [139.83, 35.5],
        [139.84, 35.5],
        [139.84, 35.51],
        [139.83, 35.5],
      ],
    ],
  },
  mooring_m: 1000,
  enabled: true,
  capacity_factor: 1,
  terminals: null,
  kind_label: "国際戦略港湾",
  scale: 2,
  terminal_kinds: ["container", "bulk"],
  custom_terminals: false,
};

const detail: PortDetail = {
  ...port,
  outlook_days: 60,
  available_terminals: [
    {
      kind: "liquid",
      storage: 600000,
      handling_per_day: 40000,
      gate_per_day: 40000,
      free_time_days: 30,
      trades: [],
    },
  ],
  terminal_details: [
    {
      kind: "container",
      storage: 6000,
      handling_per_day: 3000,
      gate_per_day: 4000,
      free_time_days: 7,
      liner_weekday: 2,
      cutoff_minute: 1020,
      box_t: 10,
      label: "コンテナふ頭",
      unit: "個",
      next_call: { y: 2027, m: 4, d: 7 },
      next_departure: { y: 2027, m: 4, d: 8 },
      cutoff: "水 17:00",
      import_boxes_per_call: 466,
      trades: [
        {
          direction: "import",
          product: "consumer",
          name: "日用品・雑貨",
          monthly_t: 12000,
          ship_lot_t: 1500,
          lead_time_days: 7,
          ships: 0,
          stockout_days: 0,
          min_stock_t: 0,
          avg_stock_t: 0,
          first_eta: null,
        },
      ],
    },
    {
      kind: "bulk",
      storage: 300000,
      handling_per_day: 24000,
      gate_per_day: 30000,
      free_time_days: 30,
      label: "ばら積みふ頭",
      unit: "t",
      next_call: null,
      next_departure: null,
      cutoff: null,
      import_boxes_per_call: null,
      trades: [
        {
          direction: "import",
          product: "coal",
          name: "石炭",
          monthly_t: 240000,
          ship_lot_t: 60000,
          lead_time_days: 20,
          ships: 4,
          stockout_days: 0,
          min_stock_t: 50000,
          avg_stock_t: 120000,
          first_eta: { y: 2027, m: 4, d: 21 },
        },
      ],
    },
  ],
};

describe("港", () => {
  it("地図：港域と位置、規模の大きさ", () => {
    const g = portsGeoJson(
      [port, { ...port, id: 2, kind: "local", area: null, enabled: false }],
      2,
    );
    expect(g.features).toHaveLength(3);
    expect(g.features[0]!.geometry.type).toBe("Polygon");
    expect(g.features[1]!.properties).toEqual({ id: 1, size: 4, enabled: true, selected: false });
    expect(g.features[2]!.properties).toEqual({ id: 2, size: 1, enabled: false, selected: true });
  });

  it("詳細：定期便と締切、見通し、出典", () => {
    render(<PortDetailPanel detail={detail} attribution="© OpenStreetMap contributors" />);
    expect(screen.getByTestId("port-liner").textContent).toContain("締切 水 17:00");
    expect(screen.getByTestId("port-liner").textContent).toContain("4/7");
    expect(screen.getByLabelText("ばら積みふ頭の見通し").textContent).toContain("4/21");
    expect(screen.getByTestId("port-attribution").textContent).toContain("OpenStreetMap");
  });

  it("調整：使う・倍率・品目の量・ふ頭を足す（位置は送らない）", () => {
    const onSave = vi.fn();
    render(
      <PortInspector
        port={port}
        detail={detail}
        products={[
          { id: "coal", name: "石炭" },
          { id: "consumer", name: "日用品・雑貨" },
        ]}
        busy={false}
        onSave={onSave}
      />,
    );
    fireEvent.click(screen.getByLabelText("港を使う"));
    fireEvent.change(screen.getByLabelText("港の能力の倍率"), { target: { value: "1.5" } });
    fireEvent.change(screen.getByLabelText("石炭の月間の量"), { target: { value: "100000" } });
    fireEvent.click(screen.getByRole("button", { name: "液体ふ頭を足す" }));
    fireEvent.click(screen.getByRole("button", { name: "港の調整を保存" }));
    const u = onSave.mock.calls[0]![0];
    expect(Object.keys(u).sort()).toEqual(["capacity_factor", "enabled", "id", "terminals"]);
    expect(u.enabled).toBe(false);
    expect(u.capacity_factor).toBe(1.5);
    expect(u.terminals.map((t: { kind: string }) => t.kind)).toEqual([
      "container",
      "bulk",
      "liquid",
    ]);
    expect(u.terminals[1].trades[0].monthly_t).toBe(100000);
    // 詳細の項目（隻数など）は送らない
    expect(Object.keys(u.terminals[1].trades[0]).sort()).toEqual([
      "direction",
      "lead_time_days",
      "monthly_t",
      "product",
      "ship_lot_t",
    ]);
    expect(stripDetail(detail.terminal_details[0]!).liner_weekday).toBe(2);
  });

  it("調整：空欄・小数・非数で入力欄が壊れず、削除したふ頭を足し直せる", () => {
    const onSave = vi.fn();
    render(
      <PortInspector
        port={port}
        detail={detail}
        products={[
          { id: "coal", name: "石炭" },
          { id: "consumer", name: "日用品・雑貨" },
        ]}
        busy={false}
        onSave={onSave}
      />,
    );
    const monthly = screen.getByLabelText("石炭の月間の量") as HTMLInputElement;
    fireEvent.change(monthly, { target: { value: "" } });
    expect(monthly.value).toBe("");
    fireEvent.change(monthly, { target: { value: "12.5" } });
    expect(monthly.value).toBe("12.5");
    fireEvent.change(monthly, { target: { value: "abc" } });
    expect(monthly.value).toBe("abc");
    fireEvent.change(screen.getByLabelText("港の能力の倍率"), { target: { value: "xyz" } });
    fireEvent.click(screen.getByRole("button", { name: "港の調整を保存" }));
    const u = onSave.mock.calls[0]![0];
    expect(Number.isFinite(u.capacity_factor)).toBe(true);
    expect(u.capacity_factor).toBe(0);
    expect(Number.isFinite(u.terminals[1].trades[0].monthly_t)).toBe(true);
    expect(u.terminals[1].trades[0].monthly_t).toBe(-1);
    // 元からあるふ頭を消しても、その場でもう一度足せる
    const bulkBox = screen.getByTestId("port-terminal-bulk");
    const delBtn = bulkBox.querySelector("button")!;
    fireEvent.click(delBtn);
    expect(screen.queryByTestId("port-terminal-bulk")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "ばら積みふ頭を足す" }));
    expect(screen.getByTestId("port-terminal-bulk")).not.toBeNull();
  });
});

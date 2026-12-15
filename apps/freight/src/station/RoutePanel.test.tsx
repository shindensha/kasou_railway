// trace: T-209, T-210
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RouteView, StationDetail } from "../ipc";
import { RouteInspector, RouteTable, RouteTryPanel, routeMarks } from "./RoutePanel";
import { Schematic } from "./Schematic";

afterEach(cleanup);

const route = (o: Partial<RouteView>): RouteView => ({
  index: 0,
  name: "場内1 → 出発2",
  entry: 1,
  exit: 2,
  kind: "main",
  length_m: 665,
  speed_kmh: 100,
  diverging: false,
  short_overlap: false,
  path: [{ segment: 10, from_m: 0, to_m: 600, dir: "ab" }],
  overlap: [{ segment: 10, from_m: 600, to_m: 700, dir: "ab" }],
  points: [{ node: 100, pos: "normal" }],
  flank: [],
  tvds: ["1T", "2T"],
  overlap_tvds: ["3T"],
  stations: [1],
  conflicts: [{ route: 1, reasons: ["軌道回路の共有", "分岐器の向き"] }],
  block: null,
  ...o,
});

const routes: RouteView[] = [
  route({}),
  route({
    index: 1,
    name: "場内1 → 出発4",
    diverging: true,
    speed_kmh: 45,
    path: [{ segment: 11, from_m: 0, to_m: 800, dir: "ab" }],
    points: [{ node: 100, pos: "reverse" }],
    conflicts: [{ route: 0, reasons: ["軌道回路の共有", "分岐器の向き"] }],
  }),
  route({
    index: 2,
    name: "入換5 → 車止め",
    kind: "shunt",
    exit: null,
    overlap: [],
    overlap_tvds: [],
    points: [],
    conflicts: [],
  }),
];

const detail: StationDetail = {
  station: { id: 1, name: "見本駅", kind: "freight", kind_label: "貨物駅", area: [], tracks: 2 },
  layout: {
    segs: [
      {
        id: 10,
        points: [
          [0, 0],
          [1000, 0],
        ],
      },
      {
        id: 11,
        points: [
          [100, 0],
          [140, 1],
          [860, 1],
          [900, 0],
        ],
      },
    ],
    switches: [],
    x_min: 0,
    x_max: 1000,
    lane_min: 0,
    lane_max: 1,
  },
  tracks: [
    {
      id: 10,
      length_m: 1000,
      class: "main",
      number: "1番線",
      uses: [],
      priority: 5,
      ends: ["switch", "switch"],
      default_effective_len_m: 928,
      parallel: false,
    },
    {
      id: 11,
      length_m: 800,
      class: "submain",
      number: "2番線",
      uses: [],
      priority: 30,
      ends: ["switch", "switch"],
      default_effective_len_m: 728,
      parallel: false,
    },
  ],
  switches: [],
  platforms: [],
};

describe("進路表・競合（T-209）", () => {
  it("進路表：選ぶ・試す印", () => {
    const onSelect = vi.fn();
    const onToggle = vi.fn();
    render(
      <RouteTable
        routes={routes}
        selected={1}
        trying={[0]}
        onSelect={onSelect}
        onToggleTry={onToggle}
      />,
    );
    const table = screen.getByLabelText("進路表");
    expect(within(table).getByText("場内1 → 出発4").closest("tr")?.className).toBe("is-selected");
    expect(within(table).getByText("100反位")).toBeTruthy();
    expect(within(table).getByText("入換")).toBeTruthy();
    fireEvent.click(within(table).getByText("場内1 → 出発2"));
    expect(onSelect).toHaveBeenCalledWith(0);
    // 試す印は行の選択とは別
    fireEvent.click(screen.getByLabelText("場内1 → 出発4 を試す"));
    expect(onToggle).toHaveBeenCalledWith(1);
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect((screen.getByLabelText("場内1 → 出発2 を試す") as HTMLInputElement).checked).toBe(true);
  });

  it("進路がなければ案内", () => {
    render(
      <RouteTable
        routes={[]}
        selected={null}
        trying={[]}
        onSelect={() => undefined}
        onToggleTry={() => undefined}
      />,
    );
    expect(screen.getByText(/信号を置くと/)).toBeTruthy();
  });

  it("詳細：分岐器・過走余裕・競合（押すとその進路を選ぶ）", () => {
    const onSelect = vi.fn();
    render(<RouteInspector route={routes[0]!} all={routes} onSelect={onSelect} />);
    expect(screen.getByText("100 定位")).toBeTruthy();
    expect(screen.getByText("1T → 2T")).toBeTruthy();
    expect(screen.getByText("3T")).toBeTruthy();
    fireEvent.click(screen.getByText(/場内1 → 出発4（軌道回路の共有・分岐器の向き）/));
    expect(onSelect).toHaveBeenCalledWith(1);
    cleanup();
    render(<RouteInspector route={routes[2]!} all={routes} onSelect={onSelect} />);
    expect(screen.getByText("なし（車止めまで）")).toBeTruthy();
    expect(screen.getByText("入換進路・665 m・制限 100 km/h")).toBeTruthy();
  });

  it("配線図に進路・過走余裕・競合する進路を重ねる", () => {
    const marks = routeMarks(routes, 0)!;
    expect(marks.conflicts).toEqual(routes[1]!.path);
    expect(routeMarks(routes, 99)).toBeNull();
    render(
      <Schematic detail={detail} selected={null} onSelect={() => undefined} routeMarks={marks} />,
    );
    expect(screen.getAllByTestId("route-path")).toHaveLength(1);
    expect(screen.getAllByTestId("route-overlap")).toHaveLength(1);
    expect(screen.getAllByTestId("route-conflict")).toHaveLength(1);
    expect(screen.getByTestId("route-overlap").getAttribute("stroke-dasharray")).toBe("6 4");
  });
});

describe("連動を試す（T-210）", () => {
  it("印を付けた進路を設定してみて、結果と自己点検を出す", () => {
    const onTry = vi.fn();
    const onSelf = vi.fn();
    const { rerender } = render(
      <RouteTryPanel
        all={routes}
        trying={[]}
        results={null}
        selfCheck={null}
        busy={false}
        onTry={onTry}
        onClear={() => undefined}
        onSelfCheck={onSelf}
      />,
    );
    expect((screen.getByText("連動で設定してみる") as HTMLButtonElement).disabled).toBe(true);
    rerender(
      <RouteTryPanel
        all={routes}
        trying={[0, 1]}
        results={[
          { route: 0, ok: true, state: "開通", proceed: true, message: "" },
          {
            route: 1,
            ok: false,
            state: "待機",
            proceed: false,
            message: "競合する進路（場内1 → 出発2）が設定されています",
          },
        ]}
        selfCheck={{
          routes: 3,
          steps: 10000,
          entries: 120,
          completions: 118,
          requests_ok: 900,
          requests_refused: 2000,
        }}
        busy={false}
        onTry={onTry}
        onClear={() => undefined}
        onSelfCheck={onSelf}
      />,
    );
    const list = screen.getByLabelText("試す進路");
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);
    fireEvent.click(screen.getByText("連動で設定してみる"));
    expect(onTry).toHaveBeenCalled();
    const res = screen.getByLabelText("設定の結果");
    expect(within(res).getByText(/開通（信号は進行）/)).toBeTruthy();
    expect(within(res).getByText(/断られた：競合する進路/)).toBeTruthy();
    expect(screen.getByTestId("self-check").textContent).toContain("違反なし");
    fireEvent.click(screen.getByText("連動を自己点検（1万手）"));
    expect(onSelf).toHaveBeenCalled();
  });
});

// trace: FT-401
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FacilityView, StationDetail } from "../ipc";
import { FacilityPanel } from "./FacilityPanel";
import { circle, facilitiesGeoJson } from "./facilityMap";
import { Schematic } from "./Schematic";

afterEach(cleanup);

const near = [
  { id: 3, name: "北製紙", recipe_name: "製紙工場", distance_m: 0 },
  { id: 4, name: "南倉庫", recipe_name: "倉庫", distance_m: 120.4 },
];
const view: FacilityView = {
  station: 1,
  zones: [
    {
      kind: "siding",
      label: "引き込み線",
      count: 1,
      cars: 20,
      tracks: [
        {
          segment: 11,
          number: "荷役1",
          uses: ["荷役線"],
          length_m: 400,
          effective_len_m: 370,
          reachable: true,
        },
      ],
    },
    {
      kind: "container",
      label: "コンテナホーム",
      count: 2,
      cars: 40,
      tracks: [
        {
          segment: 12,
          number: "コンテナ1",
          uses: ["コンテナホーム"],
          length_m: 400,
          effective_len_m: 370,
          reachable: false,
        },
      ],
    },
  ],
  spots: [
    {
      id: 7,
      name: "荷役1",
      track: "荷役1",
      segment: 11,
      from_m: 40,
      to_m: 390,
      chosen: null,
      site: near[0]!,
      near,
      issues: [],
    },
  ],
  docks: [
    {
      id: 2,
      name: "ホーム1",
      tracks: [{ segment: 12, from_m: 40, to_m: 360 }],
      track_names: ["コンテナ1"],
      es: true,
      issues: ["コンテナ1 は本線とつながっていません"],
    },
  ],
  tracks: [
    {
      segment: 10,
      name: "1番線",
      length_m: 1000,
      outside: false,
      usable: { segment: 10, from_m: 30, to_m: 970 },
    },
    {
      segment: 11,
      name: "荷役1",
      length_m: 400,
      outside: true,
      usable: { segment: 11, from_m: 40, to_m: 390 },
    },
    { segment: 12, name: "コンテナ1", length_m: 400, outside: false, usable: null },
  ],
  catchment: [{ id: 3, name: "北製紙", recipe_name: "製紙工場", distance_m: 12_340 }],
  catchment_total: 1,
  catchment_km: 50,
};

function setup(v = view, track: number | null = null) {
  const on = {
    onShowCatchment: vi.fn(),
    onAddZone: vi.fn(),
    onSaveSpot: vi.fn(),
    onDeleteSpot: vi.fn(),
    onSaveDock: vi.fn(),
    onDeleteDock: vi.fn(),
    onPickTrack: vi.fn(),
  };
  render(
    <FacilityPanel view={v} track={track} main={10} busy={false} showCatchment={false} {...on} />,
  );
  return on;
}
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

describe("貨物駅の構内（FT-401）", () => {
  it("区画・結び付いた拠点・集配圏と、つながっていない線路を出す", () => {
    const on = setup();
    const zones = screen.getByLabelText("構内の区画").textContent!;
    expect(zones).toContain("引き込み線：1 本・約 20 両");
    expect(zones).toContain(
      "コンテナホーム：2 本・約 40 両（本線とつながっていない線路があります）",
    );
    expect(screen.getByLabelText("荷役区間の一覧").textContent).toContain(
      "北製紙（製紙工場、敷地の中）",
    );
    const docks = screen.getByLabelText("コンテナホームの一覧").textContent!;
    expect(docks).toContain("着発線に面する");
    expect(docks).toContain("本線とつながっていません");
    expect(screen.getByLabelText("集配圏の拠点").textContent).toContain("約 12.3 km");
    fireEvent.click(screen.getByLabelText("集配圏を地図に出す"));
    expect(on.onShowCatchment).toHaveBeenCalledWith(true);
    click("ホーム1");
    expect(on.onPickTrack).toHaveBeenCalledWith(12);
  });

  it("区画を足す：種類で本数とつなぎ方の既定が変わり、範囲の誤りでは押せない", () => {
    const on = setup();
    expect((screen.getByLabelText("分岐元の線路") as HTMLSelectElement).value).toBe("10");
    change("足す区画", "yard");
    expect((screen.getByLabelText("区画の本数") as HTMLInputElement).value).toBe("4");
    change("区画の側", "right");
    change("番線名の頭", " 東 ");
    click("区画を置く");
    expect(on.onAddZone).toHaveBeenCalledWith({
      station: 1,
      kind: "yard",
      segment: 10,
      from_m: 100,
      to_m: 900,
      side: "right",
      tracks: 4,
      ends: "both",
      prefix: "東",
    });
    const put = screen.getByRole("button", { name: "区画を置く" }) as HTMLButtonElement;
    change("足す区画", "container");
    expect(put.disabled).toBe(false);
    for (const [label, bad] of [
      ["区画の本数", "3"],
      ["区画の終わり", "1200"],
      ["区画の始まり", "abc"],
    ] as const) {
      const before = (screen.getByLabelText(label) as HTMLInputElement).value;
      change(label, bad);
      expect(put.disabled).toBe(true);
      change(label, before);
      expect(put.disabled).toBe(false);
    }
  });

  it("区画を足した直後（区画の線路を選んでいる）でも、次の区画は本線から、空いている側に置く", () => {
    const on = setup(view, 11);
    expect((screen.getByLabelText("分岐元の線路") as HTMLSelectElement).value).toBe("10");
    click("区画を置く");
    expect(on.onAddZone).toHaveBeenCalledWith(
      expect.objectContaining({ kind: "siding", segment: 10, side: "auto", ends: "start" }),
    );
  });

  it("荷役区間を直す・新しく置く・消す", () => {
    const on = setup(view, 10);
    click("荷役区間 荷役1 を直す");
    change("結び付ける拠点", "4");
    change("荷役区間の線路の始まり", "50");
    click("荷役区間を保存");
    expect(on.onSaveSpot).toHaveBeenCalledWith({
      id: 7,
      station: 1,
      name: "荷役1",
      segment: 11,
      from_m: 50,
      to_m: 390,
      site: 4,
    });
    click("荷役区間 荷役1 を直す");
    click("荷役区間を消す");
    expect(on.onDeleteSpot).toHaveBeenCalledWith(7);
    // 新しい荷役区間は、配線図で選んだ線路の使える範囲から始まる
    click("荷役区間を置く");
    const g = within(screen.getByRole("group", { name: "荷役区間の設定" }));
    expect((g.getByLabelText("荷役区間の線路") as HTMLSelectElement).value).toBe("10");
    click("荷役区間を保存");
    expect(on.onSaveSpot).toHaveBeenLastCalledWith({
      id: null,
      station: 1,
      name: "荷役区間2",
      segment: 10,
      from_m: 30,
      to_m: 970,
      site: null,
    });
  });

  it("コンテナホームは両側の荷役線を選べる", () => {
    const on = setup();
    click("コンテナホーム ホーム1 を直す");
    change("反対側の荷役線", "10");
    click("コンテナホームを保存");
    expect(on.onSaveDock).toHaveBeenCalledWith({
      id: 2,
      station: 1,
      name: "ホーム1",
      tracks: [
        { segment: 12, from_m: 40, to_m: 360 },
        { segment: 10, from_m: 30, to_m: 970 },
      ],
    });
  });

  it("配線図に荷役区間とコンテナホームの帯、地図に線と集配圏の円を描く", () => {
    const t = (id: number, number: string) => ({
      id,
      length_m: 400,
      class: "siding",
      number,
      uses: [],
      priority: 1,
      ends: ["switch", "buffer"] as [string, string],
      default_effective_len_m: 370,
      parallel: false,
    });
    const seg = (id: number, lane: number) => ({
      id,
      points: [
        [0, lane],
        [400, lane],
      ] as [number, number][],
    });
    const detail = {
      station: { id: 1, name: "駅", kind: "freight", kind_label: "貨物駅", area: [], tracks: 2 },
      layout: {
        segs: [seg(11, 0), seg(12, 1)],
        switches: [],
        x_min: 0,
        x_max: 400,
        lane_min: 0,
        lane_max: 1,
      },
      tracks: [t(11, "荷役1"), t(12, "コンテナ1")],
      switches: [],
      platforms: [],
    } as unknown as StationDetail;
    render(<Schematic detail={detail} selected={null} onSelect={vi.fn()} facilities={view} />);
    expect(screen.getByTestId("facility-spot-7").textContent).toContain("荷役区間「荷役1」");
    expect(screen.getByTestId("facility-dock-2").getAttribute("stroke")).toBe("#16a085");

    const area: [number, number][] = [
      [139.7, 35.6],
      [139.72, 35.6],
      [139.71, 35.62],
    ];
    const lines = [
      { kind: "spot" as const, id: 7, station: 1, name: "荷役1", coords: area.slice(0, 2) },
    ];
    expect(facilitiesGeoJson(lines, { area }, view, false).features).toHaveLength(1);
    const g = facilitiesGeoJson(lines, { area }, view, true).features;
    expect(g.map((f) => f.properties.kind)).toEqual(["spot", "catchment"]);
    // 半径は直線で 50 ÷ 1.3 km
    const top = Math.max(...circle([139.71, 35.6], 50 / 1.3).map((p) => p[1]));
    expect((top - 35.6) * 110.94).toBeCloseTo(38.46, 1);
  });

  it("保存失敗時はフォームを閉じず、圏外になった拠点選択は自動として送る", async () => {
    const staleView: FacilityView = {
      ...view,
      spots: [{ ...view.spots[0]!, chosen: 999 }],
    };
    const onSaveSpot = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    render(
      <FacilityPanel
        view={staleView}
        track={10}
        main={10}
        busy={false}
        showCatchment={false}
        onShowCatchment={vi.fn()}
        onAddZone={vi.fn()}
        onSaveSpot={onSaveSpot}
        onDeleteSpot={vi.fn()}
        onSaveDock={vi.fn()}
        onDeleteDock={vi.fn()}
        onPickTrack={vi.fn()}
      />,
    );
    click("荷役区間 荷役1 を直す");
    change("荷役区間の名前", "北工場");
    click("荷役区間を保存");
    await waitFor(() =>
      expect(onSaveSpot).toHaveBeenCalledWith(expect.objectContaining({ name: "北工場", site: null })),
    );
    // 失敗（false）なのでフォームは開いたまま入力値が残る
    expect((screen.getByLabelText("荷役区間の名前") as HTMLInputElement).value).toBe("北工場");
    click("荷役区間を保存");
    await waitFor(() => expect(screen.queryByRole("group", { name: "荷役区間の設定" })).toBeNull());
  });
});

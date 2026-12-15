// trace: T-201, T-202, T-203, T-204, FT-003
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { StationDetail } from "../ipc";
import { RunPanel } from "../stock/RunPanel";
import { PlatformInspector, SwitchInspector, TrackInspector } from "./Inspector";
import { Schematic } from "./Schematic";

afterEach(cleanup);

const detail: StationDetail = {
  station: { id: 1, name: "見本貨物駅", kind: "yard", kind_label: "操車場", area: [], tracks: 2 },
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
    switches: [
      { id: 100, x: 100, lane: 0 },
      { id: 101, x: 900, lane: 0 },
    ],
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
      uses: ["through"],
      priority: 5,
      ends: ["switch", "switch"],
      default_effective_len_m: 928,
      parallel: false,
    },
    {
      id: 11,
      length_m: 800,
      class: "submain",
      number: "",
      uses: [],
      priority: 30,
      ends: ["switch", "switch"],
      default_effective_len_m: 728,
      parallel: false,
    },
  ],
  switches: [
    {
      node: 100,
      info: {
        number: 10,
        hand: "left",
        lead_len_m: 22,
        default_speed_kmh: 35,
        speed_override_kmh: null,
      },
      hand_label: "左開き",
      speed_kmh: 35,
      legs: [9, 10, 11],
    },
  ],
  platforms: [
    {
      id: 7,
      station: 1,
      segment: 11,
      from_m: 100,
      to_m: 600,
      side: "left",
      group: "1",
      effective_len_m: 400,
    },
  ],
};

describe("配線図（T-201）", () => {
  it("線路・分岐器・ホームを描き、クリックで選ぶ", () => {
    const onSelect = vi.fn();
    render(<Schematic detail={detail} selected={{ kind: "track", id: 11 }} onSelect={onSelect} />);
    expect(screen.getByRole("img", { name: "配線図：見本貨物駅" })).toBeTruthy();
    // 番線名（なければ「線路 N」）と番数のラベル
    expect(screen.getByText("1番線")).toBeTruthy();
    expect(screen.getByText("線路 11")).toBeTruthy();
    expect(screen.getByText("10番")).toBeTruthy();
    expect(screen.getByText("有効長 400m")).toBeTruthy();
    fireEvent.click(screen.getByTestId("track-10"));
    expect(onSelect).toHaveBeenLastCalledWith({ kind: "track", id: 10 });
    fireEvent.click(screen.getByTestId("switch-100"));
    expect(onSelect).toHaveBeenLastCalledWith({ kind: "switch", id: 100 });
    fireEvent.click(screen.getByTestId("platform-7"));
    expect(onSelect).toHaveBeenLastCalledWith({ kind: "platform", id: 7 });
    // 属性のない点（101：平面交差など）は選べない
    fireEvent.click(screen.getByTestId("switch-101"));
    expect(onSelect).toHaveBeenLastCalledWith({ kind: "platform", id: 7 });
    // 空いている所をクリックすると選択を外す
    fireEvent.click(screen.getByRole("img", { name: "配線図：見本貨物駅" }));
    expect(onSelect).toHaveBeenLastCalledWith(null);
  });
});

describe("線路の属性（T-204・FT-003・T-202・T-201）", () => {
  it("番線名・種別・貨物の用途を保存し、ホームと番線を足す", () => {
    const h = { onRole: vi.fn(), onAddPlatform: vi.fn(), onAddTrack: vi.fn() };
    render(<TrackInspector track={detail.tracks[1]!} station={1} busy={false} {...h} />);
    expect(screen.getByText(/進路の既定優先度 30/)).toBeTruthy();
    const save = screen.getByRole("button", { name: "種別・用途を保存" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("番線名"), { target: { value: "着発1" } });
    fireEvent.change(screen.getByLabelText("線路の種別"), { target: { value: "siding" } });
    fireEvent.click(screen.getByLabelText("着発線"));
    fireEvent.click(screen.getByLabelText("仕訳線"));
    fireEvent.click(save);
    expect(h.onRole).toHaveBeenCalledWith({
      segment: 11,
      number: "着発1",
      uses: ["arrival_departure", "classification"],
      class: "siding",
    });
    // ホーム：有効長を空にすると既定値（null を送る）
    fireEvent.change(screen.getAllByLabelText("ホームの始まり")[0]!, { target: { value: "50" } });
    fireEvent.change(screen.getAllByLabelText("ホームの終わり")[0]!, { target: { value: "550" } });
    fireEvent.click(screen.getByRole("button", { name: "ホームを置く" }));
    expect(h.onAddPlatform).toHaveBeenCalledWith({
      id: null,
      station: 1,
      segment: 11,
      from_m: 50,
      to_m: 550,
      side: "left",
      group: "",
      effective_len_m: null,
    });
    // 番線を足す
    fireEvent.change(screen.getByLabelText("番線の始まり"), { target: { value: "100" } });
    fireEvent.change(screen.getByLabelText("番線の終わり"), { target: { value: "700" } });
    fireEvent.change(screen.getByLabelText("番線の側"), { target: { value: "right" } });
    fireEvent.change(screen.getByLabelText("番線の分岐器の番数"), { target: { value: "12" } });
    fireEvent.change(screen.getByLabelText("番線のつなぐ端"), { target: { value: "start" } });
    fireEvent.change(screen.getByLabelText("足す番線の名前"), { target: { value: "引上線" } });
    fireEvent.click(screen.getByRole("button", { name: "番線を足す" }));
    expect(h.onAddTrack).toHaveBeenCalledWith({
      segment: 11,
      from_m: 100,
      to_m: 700,
      side: "right",
      spacing_m: 4,
      number: 12,
      ends: "start",
      class: "submain",
      name: "引上線",
    });
    // 線路の外の範囲は押せない
    fireEvent.change(screen.getByLabelText("番線の終わり"), { target: { value: "900" } });
    expect((screen.getByRole("button", { name: "番線を足す" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    // 小数の番数や線路長を超えるホーム有効長は押せない
    fireEvent.change(screen.getByLabelText("番線の終わり"), { target: { value: "700" } });
    fireEvent.change(screen.getByLabelText("番線の分岐器の番数"), { target: { value: "10.5" } });
    expect((screen.getByRole("button", { name: "番線を足す" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.change(screen.getByLabelText("ホームの有効長"), { target: { value: "900" } });
    expect((screen.getByRole("button", { name: "ホームを置く" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });
});

describe("分岐器（T-203）とホーム（T-202）", () => {
  it("番数・制限速度の上書きと既定値への戻し", () => {
    const h = { onNumber: vi.fn(), onSpeed: vi.fn() };
    render(<SwitchInspector sw={detail.switches[0]!} busy={false} {...h} />);
    expect(screen.getByTestId("switch-speed").textContent).toBe("35 km/h（番数からの既定値）");
    expect(screen.getByText("左開き")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("分岐器 100 の番数"), { target: { value: "16" } });
    expect(h.onNumber).toHaveBeenCalledWith(16);
    expect(
      (screen.getByRole("button", { name: "既定値に戻す" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.change(screen.getByLabelText("分岐側の制限速度"), { target: { value: "300" } });
    expect(
      (screen.getByRole("button", { name: "制限速度を上書き" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.change(screen.getByLabelText("分岐側の制限速度"), { target: { value: "30" } });
    fireEvent.click(screen.getByRole("button", { name: "制限速度を上書き" }));
    expect(h.onSpeed).toHaveBeenCalledWith(30);
    cleanup();
    const over = {
      ...detail.switches[0]!,
      speed_kmh: 30,
      info: { ...detail.switches[0]!.info, speed_override_kmh: 30 },
    };
    render(<SwitchInspector sw={over} busy={false} {...h} />);
    expect(screen.getByTestId("switch-speed").textContent).toContain("既定 35 km/h を上書き");
    fireEvent.click(screen.getByRole("button", { name: "既定値に戻す" }));
    expect(h.onSpeed).toHaveBeenLastCalledWith(null);
  });

  it("ホームの有効長は線路より長くできない", () => {
    const h = { onSave: vi.fn(), onDelete: vi.fn() };
    render(
      <PlatformInspector p={detail.platforms[0]!} track={detail.tracks[1]} busy={false} {...h} />,
    );
    fireEvent.change(screen.getByLabelText("ホームの有効長"), { target: { value: "900" } });
    expect(
      (screen.getByRole("button", { name: "ホームを保存" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.change(screen.getByLabelText("ホームの有効長"), { target: { value: "500" } });
    fireEvent.click(screen.getByRole("button", { name: "ホームを保存" }));
    expect(h.onSave).toHaveBeenCalledWith(
      expect.objectContaining({ id: 7, effective_len_m: 500, segment: 11 }),
    );
    fireEvent.click(screen.getByRole("button", { name: "ホームを消す" }));
    expect(h.onDelete).toHaveBeenCalled();
  });
});

describe("走行計算のホーム停車（T-202）", () => {
  it("ホームを選ぶと、その番線を経由して停車する", () => {
    const onRun = vi.fn();
    const consist = {
      id: 1,
      name: "試験列車",
      slots: [],
      summary: {
        length_m: 222,
        cars: 11,
        mass_t: 489,
        hauled_t: 389,
        max_speed_kmh: 110,
        start_force_kn: 330,
        start_accel_kmhps: 2,
        brake_decel_kmhps: 2.6,
        gauges: [1067],
      },
      issues: [],
    };
    const lines = [
      {
        id: 5,
        name: "東西線",
        color: null,
        length_m: 2000,
        start_km_m: 0,
        km_from: "0k000",
        km_to: "2k000",
        segments: 3,
        breaks: [],
      },
    ];
    render(
      <RunPanel
        consists={[consist]}
        lines={lines}
        tracks={[{ id: 11, label: "見本貨物駅 線路 11" }]}
        platforms={[{ id: 7, segment: 11, label: "見本貨物駅 線路 11（有効長 400 m）" }]}
        busy={false}
        result={null}
        error={null}
        onRun={onRun}
      />,
    );
    fireEvent.change(screen.getByLabelText("停車するホーム"), { target: { value: "7" } });
    fireEvent.change(screen.getByLabelText("ホームの停車時間"), { target: { value: "120" } });
    fireEvent.click(screen.getByRole("button", { name: "計算する" }));
    expect(onRun).toHaveBeenCalledWith({
      consist_id: 1,
      line_id: 5,
      reverse: false,
      stops: [{ platform: 7, dwell_s: 120 }],
      via: [11],
      propelling: false,
    });
    // ホームの停車時間が空のときは計算できない
    fireEvent.change(screen.getByLabelText("ホームの停車時間"), { target: { value: "" } });
    expect((screen.getByRole("button", { name: "計算する" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("削除された経由番線のIDが残らない", () => {
    const onRun = vi.fn();
    const consist = {
      id: 1,
      name: "試験列車",
      slots: [],
      summary: {
        length_m: 222,
        cars: 11,
        mass_t: 489,
        hauled_t: 389,
        max_speed_kmh: 110,
        start_force_kn: 330,
        start_accel_kmhps: 2,
        brake_decel_kmhps: 2.6,
        gauges: [1067],
      },
      issues: [],
    };
    const lines = [
      {
        id: 5,
        name: "東西線",
        color: null,
        length_m: 2000,
        start_km_m: 0,
        km_from: "0k000",
        km_to: "2k000",
        segments: 3,
        breaks: [],
      },
    ];
    const { rerender } = render(
      <RunPanel
        consists={[consist]}
        lines={lines}
        tracks={[{ id: 11, label: "見本貨物駅 2番線" }]}
        platforms={[]}
        busy={false}
        result={null}
        error={null}
        onRun={onRun}
      />,
    );
    fireEvent.change(screen.getByLabelText("経由する番線"), { target: { value: "11" } });
    rerender(
      <RunPanel
        consists={[consist]}
        lines={lines}
        tracks={[]}
        platforms={[]}
        busy={false}
        result={null}
        error={null}
        onRun={onRun}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "計算する" }));
    expect(onRun).toHaveBeenCalledWith({
      consist_id: 1,
      line_id: 5,
      reverse: false,
      stops: [],
      via: [],
      propelling: false,
    });
  });
});

// trace: T-207, T-208
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SignalView, SignallingView, StationDetail } from "../ipc";
import { Schematic, atOnSeg, laneAt, xOnSeg } from "./Schematic";
import {
  JointInspector,
  SignalInspector,
  SignallingPanel,
  signalSummary,
  signalsGeoJson,
} from "./SignalPanel";

afterEach(cleanup);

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

const sig = (o: Partial<SignalView>): SignalView => ({
  id: 1,
  name: "見本駅 出発1",
  kind: "starting",
  kind_label: "出発",
  segment: 11,
  at_m: 745,
  dir: "ab",
  aspects: "5",
  origin: "auto",
  station: 1,
  lon: 139.7,
  lat: 35.6,
  bearing_deg: 90,
  chain: ["停止", "注意", "減速", "進行", "進行"],
  ...o,
});

const view: SignallingView = {
  joints: [
    { id: 1, segment: 11, at_m: 55, origin: "auto", lon: 139.7, lat: 35.6 },
    { id: 2, segment: 11, at_m: 745, origin: "pinned", lon: 139.7, lat: 35.6 },
  ],
  signals: [
    sig({}),
    sig({ id: 2, name: "見本駅 出発2", at_m: 55, dir: "ba" }),
    sig({
      id: 3,
      name: "閉塞1",
      kind: "block",
      kind_label: "閉塞",
      segment: 10,
      at_m: 300,
      station: null,
    }),
  ],
  tvds: [
    {
      index: 0,
      name: "1T",
      length_m: 1000,
      pieces: [{ segment: 10, from_m: 0, to_m: 1000 }],
      nodes: [100],
    },
    {
      index: 1,
      name: "2T",
      length_m: 690,
      pieces: [{ segment: 11, from_m: 55, to_m: 745 }],
      nodes: [],
    },
  ],
  issues: [],
  removed: 1,
};

describe("配線図の信号機・継目（T-207・T-208）", () => {
  it("位置の換算（線路の a 端からの距離 ↔ 配線図の横位置）", () => {
    const s = detail.layout.segs[1]!;
    expect(xOnSeg(s, 800, 0)).toBe(100);
    expect(xOnSeg(s, 800, 400)).toBe(500);
    expect(atOnSeg(s, 800, 500)).toBe(400);
    expect(atOnSeg(s, 800, 2000)).toBe(800);
    expect(laneAt(s.points, 120)).toBeCloseTo(0.5);
    expect(laneAt(s.points, 500)).toBe(1);
  });

  it("継目・信号機を描き、クリックで選ぶ。軌道回路を色分けできる", () => {
    const onSelect = vi.fn();
    const { rerender } = render(
      <Schematic detail={detail} selected={null} onSelect={onSelect} signalling={view} />,
    );
    expect(screen.getByTestId("joint-1")).toBeTruthy();
    expect(screen.getByTestId("signal-3")).toBeTruthy();
    expect(screen.queryByTestId("tvd-1")).toBeNull();
    fireEvent.click(screen.getByTestId("signal-2"));
    expect(onSelect).toHaveBeenLastCalledWith({ kind: "signal", id: 2 });
    fireEvent.click(screen.getByTestId("joint-2"));
    expect(onSelect).toHaveBeenLastCalledWith({ kind: "joint", id: 2 });
    rerender(
      <Schematic detail={detail} selected={null} onSelect={onSelect} signalling={view} showTvd />,
    );
    expect(screen.getByTestId("tvd-0")).toBeTruthy();
    expect(screen.getByTestId("tvd-1")).toBeTruthy();
  });

  it("継目を足す道具：線路をクリックした位置に継目を足す（選ばない）", () => {
    const onSelect = vi.fn();
    const onAddJoint = vi.fn();
    render(
      <Schematic
        detail={detail}
        selected={null}
        onSelect={onSelect}
        signalling={view}
        onAddJoint={onAddJoint}
      />,
    );
    // 配線図の横 500（画面の 40 + 920 × 0.5）＝ 1番線（1000 m）の 500 m
    fireEvent.click(screen.getByTestId("track-10"), { clientX: 500, clientY: 50 });
    expect(onAddJoint).toHaveBeenCalledTimes(1);
    const [seg, at] = onAddJoint.mock.calls[0] as [number, number];
    expect(seg).toBe(10);
    expect(at).toBeCloseTo(500, 6);
    expect(onSelect).not.toHaveBeenCalled();
  });
});

describe("信号・軌道回路のパネル（T-207・T-208）", () => {
  it("数をまとめて出し、現示体系を選んで自動で置く", () => {
    const onGenerate = vi.fn();
    const onShowTvd = vi.fn();
    render(
      <SignallingPanel
        view={view}
        busy={false}
        showTvd={false}
        onShowTvd={onShowTvd}
        addingJoint={false}
        onAddingJoint={() => undefined}
        onGenerate={onGenerate}
        onClear={() => undefined}
        onPickIssue={() => undefined}
      />,
    );
    expect(signalSummary(view)).toBe("出発 2・閉塞 1");
    expect(screen.getByTestId("signal-summary").textContent).toContain("軌道回路 2");
    expect(screen.getByTestId("signal-summary").textContent).toContain("手動で消した所 1");
    expect(screen.getByTestId("signal-check-ok")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("現示体系"), { target: { value: "3" } });
    fireEvent.click(screen.getByText("信号を自動で置く"));
    expect(onGenerate).toHaveBeenCalledWith("3");
    fireEvent.click(screen.getByLabelText("軌道回路を色分け"));
    expect(onShowTvd).toHaveBeenCalledWith(true);
    // 手動で消した印だけが残っているときも「すべて消す」が押せる
    cleanup();
    const removedOnly: SignallingView = { joints: [], signals: [], tvds: [], issues: [], removed: 2 };
    render(
      <SignallingPanel
        view={removedOnly}
        busy={false}
        showTvd={false}
        onShowTvd={() => undefined}
        addingJoint={false}
        onAddingJoint={() => undefined}
        onGenerate={() => undefined}
        onClear={() => undefined}
        onPickIssue={() => undefined}
      />,
    );
    expect((screen.getByText("すべて消す") as HTMLButtonElement).disabled).toBe(false);
  });

  it("検査の結果を出し、押すと関係する信号機を選ぶ", () => {
    const onPick = vi.fn();
    const withIssues: SignallingView = {
      ...view,
      issues: [
        {
          kind: "spacing",
          error: true,
          message:
            "閉塞1 から 閉塞2 まで 200 m：100 km/h には 367 m 必要です（この間隔なら 60 km/h まで）",
          signals: [3, 4],
          joints: [],
          suggest_kmh: 60,
        },
        {
          kind: "no_joint",
          error: false,
          message: "閉塞2 の位置に軌道回路の継目がありません",
          signals: [4],
          joints: [],
          suggest_kmh: null,
        },
      ],
    };
    render(
      <SignallingPanel
        view={withIssues}
        busy={false}
        showTvd={false}
        onShowTvd={() => undefined}
        addingJoint={false}
        onAddingJoint={() => undefined}
        onGenerate={() => undefined}
        onClear={() => undefined}
        onPickIssue={onPick}
      />,
    );
    const box = screen.getByLabelText("信号の検査");
    expect(within(box).getByText("検査：エラー 1・注意 1")).toBeTruthy();
    fireEvent.click(within(box).getByText(/60 km\/h まで/));
    expect(onPick).toHaveBeenCalledWith(3, null);
  });

  it("信号機の属性：位置の範囲を検査し、直した値を保存する", () => {
    const onSave = vi.fn();
    render(
      <SignalInspector
        s={view.signals[0]!}
        segLength={800}
        busy={false}
        onSave={onSave}
        onDelete={() => undefined}
      />,
    );
    const save = screen.getByText("信号機を保存") as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    expect(screen.getByLabelText("現示の並び").textContent).toContain("停止 ← 注意 ← 減速");
    fireEvent.change(screen.getByLabelText("信号機の位置"), { target: { value: "900" } });
    expect(screen.getByText(/位置は 0〜800 m/)).toBeTruthy();
    expect(save.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("信号機の位置"), { target: { value: "700" } });
    fireEvent.change(screen.getByLabelText("信号機の名前"), { target: { value: "あ".repeat(31) } });
    expect(save.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("信号機の名前"), { target: { value: "見本駅 出発1" } });
    fireEvent.change(screen.getByLabelText("信号機の種別"), { target: { value: "shunt" } });
    fireEvent.click(save);
    expect(onSave).toHaveBeenCalledWith({
      id: 1,
      name: "見本駅 出発1",
      kind: "shunt",
      aspects: "5",
      dir: "ab",
      at_m: 700,
    });
  });

  it("継目の属性と、地図の点", () => {
    const onDelete = vi.fn();
    render(<JointInspector j={view.joints[1]!} tvdName="2T" busy={false} onDelete={onDelete} />);
    expect(screen.getByText(/手動・a 端側の軌道回路 2T/)).toBeTruthy();
    fireEvent.click(screen.getByText("継目を消す（軌道回路をつなぐ）"));
    expect(onDelete).toHaveBeenCalled();
    const g = signalsGeoJson(view, 3);
    expect(g.features).toHaveLength(5);
    expect(g.features.filter((f) => f.properties.kind === "joint")).toHaveLength(2);
    expect(
      g.features.find((f) => f.properties.id === 3 && f.properties.kind === "block")?.properties
        .selected,
    ).toBe(true);
    expect(signalsGeoJson(null, null).features).toHaveLength(0);
  });
});

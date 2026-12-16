// trace: T-108, T-109, T-111, T-115, T-116
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_ATTRS, type NetView, type SegDetail } from "../ipc";
import { nearestOnPolyline } from "../map/MapView";
import { applyFix, AttrsPanel, CrossingList, ManualPanel } from "./EditPanels";
import { NetworkList } from "./NetworkList";
import { SegmentPanel } from "./SegmentPanel";

afterEach(cleanup);

describe("編集の補助（M2 の仕上げ）", () => {
  it("修正案は近い VIP を置き換え、なければ足す", () => {
    const v = [
      { s_m: 0, z_m: 0, rv_m: null },
      { s_m: 1000, z_m: 0, rv_m: null },
    ];
    expect(applyFix(v, 500, 7.24).map((x) => [x.s_m, x.z_m])).toEqual([
      [0, 0],
      [500, 7.2],
      [1000, 0],
    ]);
    expect(applyFix(v, 990, 8)[1]).toEqual({ s_m: 1000, z_m: 8, rv_m: null });
  });

  it("線路の上に寄せる点（画面座標）", () => {
    expect(
      nearestOnPolyline(
        [5, 3],
        [
          [0, 0],
          [10, 0],
        ],
      ),
    ).toEqual([5, 0]);
    expect(
      nearestOnPolyline(
        [-4, 1],
        [
          [0, 0],
          [10, 0],
          [10, 10],
        ],
      ),
    ).toEqual([0, 0]);
    expect(nearestOnPolyline([0, 0], [[1, 1]])).toBeNull();
  });

  it("属性・手動の指定・交差", () => {
    const onChange = vi.fn();
    render(<AttrsPanel attrs={DEFAULT_ATTRS} onChange={onChange} />);
    fireEvent.change(screen.getByLabelText("電化方式"), {
      target: { value: "none" },
    });
    expect(onChange).toHaveBeenLastCalledWith({
      ...DEFAULT_ATTRS,
      electrification: "none",
      dead_section: null,
    });
    fireEvent.change(screen.getByLabelText("最高速度"), {
      target: { value: "95" },
    });
    expect(onChange).toHaveBeenLastCalledWith({
      ...DEFAULT_ATTRS,
      max_speed_kmh: 95,
    });
    // 許容軸重：「1」→「15」と順に入力しても途中で 5 に書き換わらず 15 t を入力できる
    const axle = screen.getByLabelText("許容軸重") as HTMLInputElement;
    fireEvent.change(axle, { target: { value: "1" } });
    expect(axle.value).toBe("1");
    expect(axle.getAttribute("aria-invalid")).toBe("true");
    fireEvent.change(axle, { target: { value: "15" } });
    expect(axle.getAttribute("aria-invalid")).toBe("false");
    expect(onChange).toHaveBeenLastCalledWith({
      ...DEFAULT_ATTRS,
      max_axle_load_t: 15,
    });
    fireEvent.change(axle, { target: { value: "18.5" } });
    expect(onChange).toHaveBeenLastCalledWith({
      ...DEFAULT_ATTRS,
      max_axle_load_t: 18.5,
    });
    const onRanges = vi.fn();
    render(
      <ManualPanel
        structures={[{ from_m: 100, to_m: 300, kind: "viaduct" }]}
        speeds={[{ from_m: 0, to_m: 50, v_kmh: 45 }]}
        onChange={onRanges}
      />,
    );
    expect(screen.getByTestId("manual-structure-0").textContent).toContain("高架橋：100〜300m");
    fireEvent.click(screen.getByRole("button", { name: "この速度制限を消す" }));
    expect(onRanges).toHaveBeenCalledWith([{ from_m: 100, to_m: 300, kind: "viaduct" }], []);
    const onFix = vi.fn();
    const onLevel = vi.fn();
    render(
      <CrossingList
        crossings={[
          {
            s_m: 2220,
            s_other: 3000,
            segment: 9,
            track: 0,
            z_self: 5,
            z_other: 0,
            dz: 5,
            required: 7.2,
            ok: false,
            above: true,
            level: false,
            fix_z: 7.2,
          },
        ]}
        levelCrossings={[]}
        onFix={onFix}
        onToggleLevel={onLevel}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /修正案を適用/ }));
    expect(onFix).toHaveBeenCalledWith(2220, 7.2);
    fireEvent.click(screen.getByLabelText(/平面交差にする/));
    expect(onLevel).toHaveBeenCalledWith(9, true);
  });

  it("選んだ線路：並行線は編集できず、追従を解除できる。渡り線の入力を確かめる", () => {
    const d: SegDetail = {
      id: 2,
      parent: 1,
      children: [],
      offset_m: -4,
      length_m: 4000,
      ips: [],
      vips: [],
      class: "main",
      attrs: DEFAULT_ATTRS,
      structures: [],
      speeds: [],
      start_locked: false,
      end_locked: false,
      lines: [],
      switches: [[11, 10]],
      switch_zones: [],
    };
    const h = {
      onEdit: vi.fn(),
      onDelete: vi.fn(),
      onDetach: vi.fn(),
      onCrossover: vi.fn(),
      onSwitchNumber: vi.fn(),
      onClose: vi.fn(),
    };
    render(<SegmentPanel detail={d} neighbors={[1]} busy={false} {...h} />);
    expect((screen.getByRole("button", { name: "編集する" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.click(screen.getByRole("button", { name: "追従を解除" }));
    expect(h.onDetach).toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("分岐器 11 の番数"), {
      target: { value: "16" },
    });
    expect(h.onSwitchNumber).toHaveBeenCalledWith(11, 16);
    fireEvent.change(screen.getByLabelText("渡り線の位置"), {
      target: { value: "1500" },
    });
    fireEvent.click(screen.getByRole("button", { name: "渡り線を置く" }));
    expect(h.onCrossover).toHaveBeenCalledWith({
      from: 2,
      to: 1,
      at_m: 1500,
      reverse: false,
      number: 10,
    });
    // 範囲外の位置は送らない
    fireEvent.change(screen.getByLabelText("渡り線の位置"), {
      target: { value: "9000" },
    });
    fireEvent.click(screen.getByRole("button", { name: "渡り線を置く" }));
    expect(h.onCrossover).toHaveBeenCalledTimes(1);
  });

  it("路線の編集：名前・起点キロ程・キロ程の飛び", () => {
    const net: NetView = {
      segments: [
        {
          id: 1,
          track_class: "main",
          parallel: false,
          length_m: 3000,
          line: [],
          lines: [1],
          color: null,
        },
      ],
      lines: [
        {
          id: 1,
          name: "路線 1",
          color: null,
          length_m: 3000,
          start_km_m: 0,
          km_from: "0k000",
          km_to: "3k000",
          segments: 1,
          breaks: [],
        },
      ],
      nodes: [],
      issues: [],
    };
    const onSave = vi.fn();
    render(
      <NetworkList
        net={net}
        busy={false}
        hasProject
        costMode={false}
        onSaveLine={onSave}
        cost={null}
        costBusy={false}
        onCost={() => undefined}
        settings={null}
        onSaveSettings={() => undefined}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "路線 1 を編集" }));
    fireEvent.change(screen.getByLabelText("路線名"), {
      target: { value: "東西線" },
    });
    fireEvent.change(screen.getByLabelText("起点キロ程"), {
      target: { value: "10000" },
    });
    fireEvent.click(screen.getByRole("button", { name: "飛びを足す" }));
    fireEvent.change(screen.getByLabelText("飛びの位置"), {
      target: { value: "5000" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    expect(onSave).not.toHaveBeenCalled();
    expect(screen.getByText(/0〜3000m の数/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("飛びの位置"), {
      target: { value: "2000" },
    });
    fireEvent.change(screen.getByLabelText("飛びの後のキロ程"), {
      target: { value: "20000" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    expect(onSave).toHaveBeenCalledWith({
      id: 1,
      name: "東西線",
      color: null,
      start_km_m: 10000,
      breaks: [{ distance_m: 2000, km_m: 20000 }],
    });
  });
});

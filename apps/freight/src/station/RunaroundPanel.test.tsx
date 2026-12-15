// trace: FT-009
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RunaroundView, TrackView } from "../ipc";
import { RunaroundPanel } from "./RunaroundPanel";

afterEach(cleanup);

const track = (id: number, number: string, uses: string[] = []): TrackView => ({
  id,
  length_m: 800,
  class: "submain",
  number,
  uses,
  priority: 0,
  ends: ["switch", "switch"],
  default_effective_len_m: 760,
  parallel: false,
});

const tracks = [track(5, "1番線"), track(6, "機回し線", ["runaround"]), track(7, "3番線")];
const consists = [{ id: 1, name: "コンテナ列車", length_m: 222.6 }];

const result: RunaroundView = {
  steps: [
    { label: "開放", kind: "work", time_s: 60, distance_m: 0 },
    { label: "単機で前進し、出口側の分岐器を越える", kind: "move", time_s: 25.4, distance_m: 48 },
  ],
  total_s: 85.4,
  loco_length_m: 18,
  cars_length_m: 204.6,
  warnings: [],
};

describe("RunaroundPanel", () => {
  it("到着線を選ぶと、用途が機回し線の線路が既定になり、計算を頼む", () => {
    const onCompute = vi.fn();
    render(
      <RunaroundPanel
        tracks={tracks}
        consists={consists}
        busy={false}
        result={null}
        error={null}
        onCompute={onCompute}
      />,
    );
    const btn = screen.getByRole("button", { name: "機回しを計算する" });
    expect((btn as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("到着線"), { target: { value: "5" } });
    expect((screen.getByLabelText("機回し線") as HTMLSelectElement).value).toBe("6");
    fireEvent.change(screen.getByLabelText("到着の向き"), { target: { value: "ba" } });
    fireEvent.click(btn);
    expect(onCompute).toHaveBeenCalledWith({
      consist_id: 1,
      arrival: 5,
      runaround: 6,
      a_to_b: false,
    });
  });

  it("結果の手順と所要時間、誤りを出す", () => {
    const { rerender } = render(
      <RunaroundPanel
        tracks={tracks}
        consists={consists}
        busy={false}
        result={result}
        error={null}
        onCompute={() => undefined}
      />,
    );
    expect(screen.getByTestId("runaround-total").textContent).toBe("1分25秒");
    expect(screen.getByText("単機で前進し、出口側の分岐器を越える")).toBeTruthy();
    expect(screen.getByText("48 m")).toBeTruthy();
    rerender(
      <RunaroundPanel
        tracks={tracks}
        consists={[]}
        busy={false}
        result={null}
        error="E-STN-414 機関車が機回し線に入れません"
        onCompute={() => undefined}
      />,
    );
    expect(screen.getByText(/走れる編成がありません/)).toBeTruthy();
    expect(screen.getByText(/E-STN-414/)).toBeTruthy();
  });
});

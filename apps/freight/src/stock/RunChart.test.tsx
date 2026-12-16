// trace: T-305
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ProfilePoint, RunView } from "../ipc";
import { RunChart, compareRows, elevation, thin } from "./RunChart";

afterEach(cleanup);

/** 4 km を走り、2 km で停車する案（速度は台形） */
function makeRun(name: string, vtop: number, totalS: number): RunView {
  const profile: ProfilePoint[] = [];
  for (let i = 0; i <= 400; i++) {
    const s = i * 10;
    const t = (totalS * i) / 400;
    const local = s <= 2000 ? s : s - 2000;
    const v = Math.min(vtop, local / 10, (2000 - local) / 10);
    profile.push({
      s_m: s,
      v_kmh: Math.max(0, v),
      t_s: t,
      vmax_kmh: s > 1000 && s < 1500 ? 70 : 100,
      grade_permil: s < 2000 ? 10 : 0,
      phase: local < 500 ? "Power" : local > 1500 ? "Brake" : "Cruise",
    });
  }
  return {
    result: {
      sections: [
        {
          from_m: 0,
          to_m: 2000,
          run_ms: (totalS / 2) * 1000,
          arrive_ms: null,
          depart_ms: null,
          max_kmh: vtop,
        },
        {
          from_m: 2000,
          to_m: 4000,
          run_ms: (totalS / 2) * 1000,
          arrive_ms: null,
          depart_ms: null,
          max_kmh: vtop,
        },
      ],
      profile,
      total_ms: totalS * 1000,
      length_m: 4000,
      max_grade_permil: 10,
      train_length_m: 200,
    },
    summary: {} as RunView["summary"],
    warnings: [],
    consist_name: name,
    line_name: "本線",
  };
}

describe("運転曲線グラフの計算（T-305）", () => {
  it("間引き・縦断図・比較表", () => {
    const r = makeRun("貨物A", 60, 300);
    expect(thin(r.result.profile, 100).length).toBeLessThan(140);
    expect(thin(r.result.profile, 100)[0]).toBe(r.result.profile[0]);
    expect(thin(r.result.profile, 1000)).toBe(r.result.profile);
    // 2 km を 10‰ で上る → 約 20 m（勾配の変わる点は前後の平均）
    const z = elevation(r.result.profile);
    expect(Math.abs(z[200]! - 20)).toBeLessThan(0.1);
    expect(z[400]).toBeCloseTo(z[201]!, 6);
    const rows = compareRows([r, makeRun("貨物B", 60, 360)]);
    expect(rows.map((x) => x.label)).toEqual(["0.0〜2.0 km", "2.0〜4.0 km", "全体"]);
    expect(rows[2]!.times).toEqual([300000, 360000]);
  });
});

describe("運転曲線グラフ（T-305）", () => {
  it("距離-速度：制限速度・停車・縦断図。タブで時間-速度・時間-距離", () => {
    render(<RunChart run={makeRun("貨物A", 60, 300)} />);
    expect(screen.getByTestId("run-chart-ds")).toBeTruthy();
    expect(screen.getAllByTestId("run-stop")).toHaveLength(1);
    expect(screen.getByTestId("run-elevation")).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "時間-速度" }));
    expect(screen.getByTestId("run-chart-ts")).toBeTruthy();
    expect(screen.queryByTestId("run-elevation")).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "時間-距離" }));
    expect(screen.getByTestId("run-chart-tl")).toBeTruthy();
    expect(screen.getByText(/貨物A（本線）/)).toBeTruthy();
  });

  it("拡大・移動・全体に戻す、カーソルの値", () => {
    render(<RunChart run={makeRun("貨物A", 60, 300)} />);
    const svg = screen.getByTestId("run-chart-ds");
    fireEvent.wheel(svg, { deltaY: -100, clientX: 450 });
    expect(screen.getByText("全体を表示")).toBeTruthy();
    fireEvent.pointerDown(svg, { clientX: 450 });
    fireEvent.pointerMove(svg, { clientX: 300 });
    fireEvent.pointerUp(svg);
    expect(screen.getByTestId("run-readout").textContent).toMatch(/km・.*km\/h（制限/);
    fireEvent.doubleClick(svg);
    expect(screen.queryByText("全体を表示")).toBeNull();
  });

  it("比較：残す・重ねる・差の表・外す", () => {
    const onPin = vi.fn();
    const onUnpin = vi.fn();
    const { rerender } = render(
      <RunChart run={makeRun("貨物A", 60, 300)} compare={[]} onPin={onPin} onUnpin={onUnpin} />,
    );
    fireEvent.click(screen.getByText("比較に残す（0／3）"));
    expect(onPin).toHaveBeenCalled();
    rerender(
      <RunChart
        run={makeRun("貨物A", 60, 300)}
        compare={[makeRun("貨物B", 50, 330), makeRun("貨物C", 70, 280)]}
        onPin={onPin}
        onUnpin={onUnpin}
      />,
    );
    expect(screen.getByTestId("run-compare-0")).toBeTruthy();
    expect(screen.getByTestId("run-compare-1")).toBeTruthy();
    const table = screen.getByLabelText("比較");
    const total = within(table).getByText("全体").closest("tr")!;
    expect(total.textContent).toContain("+30 秒");
    expect(total.textContent).toContain("−20 秒");
    fireEvent.click(screen.getByLabelText("比較 1 を外す"));
    expect(onUnpin).toHaveBeenCalledWith(0);
    rerender(
      <RunChart
        run={makeRun("貨物A", 60, 300)}
        compare={[makeRun("B", 50, 1), makeRun("C", 50, 1), makeRun("D", 50, 1)]}
        onPin={onPin}
      />,
    );
    expect((screen.getByText("比較に残す（3／3）") as HTMLButtonElement).disabled).toBe(true);
  });

  it("比較案の方が長い時間-速度グラフで終端より右を差しても起点に戻らない", () => {
    render(<RunChart run={makeRun("貨物A", 60, 300)} compare={[makeRun("貨物B", 50, 420)]} />);
    fireEvent.click(screen.getByRole("tab", { name: "時間-速度" }));
    fireEvent.pointerMove(screen.getByTestId("run-chart-ts"), { clientX: 880 });
    expect(screen.getByTestId("run-readout").textContent).toContain("4.00 km");
  });

  it("計算する前は案内", () => {
    render(<RunChart run={null} />);
    expect(screen.getByTestId("run-chart-empty")).toBeTruthy();
  });
});

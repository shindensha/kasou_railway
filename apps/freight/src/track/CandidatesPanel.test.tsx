// trace: T-113
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Candidate } from "../ipc";
import { CandidatesPanel } from "./CandidatesPanel";

const cand = (key: string, name: string, len: number, valid: boolean): Candidate => ({
  key,
  name,
  ips: [],
  line: [],
  stats: {
    length_m: len,
    max_grade_permil: 24.9,
    mean_grade_permil: 8.2,
    min_radius_m: key === "shortest" ? null : 600,
    tunnel_m: 1200,
    bridge_viaduct_m: 300,
    earthwork_m3: 152_000,
    cost: null,
    run_time_s: 1234,
  },
  valid,
  errors: valid ? 0 : 2,
});

describe("ルート候補の比較表（T-113）", () => {
  it("延長・勾配・最小半径・時分を並べ、選ぶ・使うを知らせる", () => {
    const onSelect = vi.fn();
    const onUse = vi.fn();
    render(
      <CandidatesPanel
        view={{ cell_m: 100, candidates: [cand("shortest", "最短距離", 30765, true), cand("gentle", "勾配優先", 35614, false)], notes: [] }}
        busy={false}
        error={null}
        selected="shortest"
        onSelect={onSelect}
        onUse={onUse}
        onClose={() => undefined}
      />,
    );
    const row = screen.getByTestId("cand-shortest");
    expect(row.textContent).toContain("30.77");
    expect(row.textContent).toContain("24.9／8.2");
    expect(row.textContent).toContain("20分34秒");
    expect(screen.queryByTitle("建設費（評価指標）")).toBeNull();
    fireEvent.click(screen.getByTestId("cand-gentle"));
    expect(onSelect).toHaveBeenCalledWith("gentle");
    const use = screen.getAllByRole("button", { name: /使う/ });
    expect(use[1]?.textContent).toContain("⚠");
    fireEvent.click(use[0] as HTMLElement);
    expect(onUse).toHaveBeenCalledWith("shortest");
    expect(onSelect).toHaveBeenCalledTimes(1);
  });
});

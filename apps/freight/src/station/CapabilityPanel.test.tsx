// trace: T-205, T-206, T-213
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CapabilityView } from "../ipc";
import {
  CapabilityBadges,
  CapabilityDetail,
  StablingPlanner,
  TemplatePanel,
} from "./CapabilityPanel";

afterEach(cleanup);

const view: CapabilityView = {
  capability: {
    train_len_m: 200,
    entries_a: 1,
    entries_b: 1,
    cross: {
      possible: true,
      simultaneous: false,
      through_track: true,
      pairs: [
        [3, 4],
        [4, 3],
      ],
    },
    overtake_ab: { wait: 4, pass_speed_kmh: null },
    overtake_ba: { wait: 4, pass_speed_kmh: 35 },
    turnback_a: 4,
    turnback_b: null,
  },
  yard: {
    arrival_departure: 2,
    classification: 4,
    classification_cars: 88,
    stabling: [
      { segment: 9, number: "留置1", effective_len_m: 400, capacity: 1, access: "one_end" },
    ],
  },
};

describe("配線能力（T-206）", () => {
  it("バッジは可・不可・対象外を色分けする", () => {
    render(<CapabilityBadges c={view.capability} />);
    const list = screen.getByRole("list", { name: "配線能力" });
    expect(list.querySelector(".is-yes")?.textContent).toBe("交換：可");
    expect(screen.getByText("同時進入：不可").className).toBe("is-no");
    expect(screen.getByText("折返し B：不可")).toBeTruthy();
    cleanup();
    render(<CapabilityBadges c={{ ...view.capability, cross: null }} />);
    expect(screen.getByText("交換：対象外").className).toBe("is-na");
  });

  it("詳細と、列車長を変えての判定", () => {
    const onLen = vi.fn();
    render(<CapabilityDetail view={view} len={200} onLen={onLen} />);
    expect(screen.getByText("線路 4 で待避、通過 制限なし")).toBeTruthy();
    expect(screen.getByText("線路 4 で待避、通過 35 km/h")).toBeTruthy();
    expect(screen.getByTestId("yard-summary").textContent).toContain("仕訳線 4 本");
    const input = screen.getByLabelText("判定する列車長");
    fireEvent.change(input, { target: { value: "5" } });
    expect(input.getAttribute("aria-invalid")).toBe("true");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onLen).not.toHaveBeenCalled();
    fireEvent.change(input, { target: { value: "400" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onLen).toHaveBeenCalledWith(400);
  });
});

describe("配線テンプレート（T-205）", () => {
  it("選んだテンプレートを置く", () => {
    const onApply = vi.fn();
    render(
      <TemplatePanel
        templates={[
          {
            id: "passing",
            name: "単線行違い（1線スルー）",
            description: "本線を通す",
            need: "single",
            min_len_m: 500,
            kind: null,
          },
          {
            id: "double_side",
            name: "相対式2線（複線）",
            description: "複線にホーム",
            need: "double",
            min_len_m: 300,
            kind: null,
          },
        ]}
        busy={false}
        onApply={onApply}
      />,
    );
    expect(screen.getByText(/単線の駅で、駅エリアの中の本線が 500 m 以上/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("テンプレート"), { target: { value: "double_side" } });
    expect(screen.getByText(/複線の駅で/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "この駅に置く" }));
    expect(onApply).toHaveBeenCalledWith("double_side");
  });
});

describe("留置計画（T-213）", () => {
  it("奥から手前の順に編成と出庫順を並べて調べ、結果を出す", () => {
    const onCheck = vi.fn();
    const consists = [
      { name: "見本A", length_m: 222 },
      { name: "見本B", length_m: 180 },
    ];
    const { rerender } = render(
      <StablingPlanner
        tracks={view.yard.stabling}
        consists={consists}
        busy={false}
        results={null}
        onCheck={onCheck}
      />,
    );
    const check = screen.getByRole("button", { name: "留置計画を調べる" }) as HTMLButtonElement;
    expect(check.disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "編成を足す" }));
    fireEvent.click(screen.getByRole("button", { name: "編成を足す" }));
    fireEvent.change(screen.getByLabelText("留置1 の 2 番目の編成"), {
      target: { value: "見本B" },
    });
    fireEvent.change(screen.getByLabelText("留置1 の 1 番目の出庫順"), { target: { value: "0" } });
    fireEvent.change(screen.getByLabelText("留置1 の 2 番目の出庫順"), { target: { value: "1" } });
    fireEvent.click(check);
    expect(onCheck).toHaveBeenCalledWith({
      tracks: [
        {
          segment: 9,
          consists: [
            { name: "見本A", length_m: 222, depart_order: 0 },
            { name: "見本B", length_m: 180, depart_order: 1 },
          ],
        },
      ],
    });
    // 出庫順が数でない・空のときは調べられない
    fireEvent.change(screen.getByLabelText("留置1 の 2 番目の出庫順"), { target: { value: "x" } });
    expect(check.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("留置1 の 2 番目の出庫順"), { target: { value: "" } });
    expect(check.disabled).toBe(true);
    // 選択していた編成名が消えても残っている編成で再計算できる
    fireEvent.change(screen.getByLabelText("留置1 の 2 番目の出庫順"), { target: { value: "1" } });
    rerender(
      <StablingPlanner
        tracks={view.yard.stabling}
        consists={[{ name: "見本C", length_m: 150 }]}
        busy={false}
        results={[
          {
            segment: 9,
            number: "留置1",
            effective_len_m: 400,
            used_m: 404,
            issues: [
              "収容超過：編成の長さの合計 404.0 m（間隔を含む）が有効長 400.0 m を超えています",
            ],
          },
        ]}
        onCheck={onCheck}
      />,
    );
    expect(check.disabled).toBe(false);
    expect(screen.getByRole("list", { name: "留置計画の結果" }).textContent).toContain(
      "留置1：収容超過",
    );
  });
});

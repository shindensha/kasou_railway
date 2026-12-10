// trace: T-114
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { CostTable } from "./CostTable";

describe("建設費の内訳（T-114）", () => {
  it("項目・数量・合計を出す。建設費モードでなければ何も出さない", () => {
    const { container } = render(<CostTable cost={null} />);
    expect(container.innerHTML).toBe("");
    render(
      <CostTable
        cost={{
          items: [
            { key: "tunnel", label: "トンネル", quantity: 0.5, unit: "km", amount: 40 },
            { key: "earthwork", label: "土工", quantity: 4800, unit: "m³", amount: 1.92 },
          ],
          total: 41.92,
        }}
      />,
    );
    expect(screen.getByTestId("cost-tunnel").textContent).toContain("0.50 km");
    expect(screen.getByTestId("cost-earthwork").textContent).toContain("4,800 m³");
    expect(screen.getByText("41.9")).toBeTruthy();
  });
});

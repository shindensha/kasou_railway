// trace: T-211
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SectionView } from "../ipc";
import { BlockPanel } from "./BlockPanel";
import { RouteInspector } from "./RoutePanel";

afterEach(cleanup);

const single: SectionView = {
  index: 0,
  key: 7,
  name: "A駅〜B駅",
  stations: [1, 2],
  length_m: 5600,
  double: false,
  direction: null,
  method: "single_auto",
  method_label: "単線自動閉塞",
  configured: false,
  default_method: "single_auto",
  exchange_s: 30,
  headway: "駅間を方向付きで押さえ、閉塞区間ごとに続行",
  options: [
    { code: "single_auto", label: "単線自動閉塞" },
    { code: "single_one", label: "特殊自動閉塞相当（駅間1閉塞）" },
    { code: "token", label: "票券閉塞相当（通票）" },
    { code: "moving", label: "移動閉塞" },
  ],
  segments: [7, 8, 9],
};

const double: SectionView = {
  ...single,
  key: 20,
  name: "A駅〜C駅",
  double: true,
  direction: "A駅 → C駅",
  method: "auto",
  method_label: "自動閉塞",
  default_method: "auto",
  headway: "閉塞区間ごと",
  options: [{ code: "auto", label: "自動閉塞" }, ...single.options],
};

describe("駅間の閉塞（T-211）", () => {
  it("区間ごとの方式（既定・単線・複線の向き）を出し、選ぶと設定する", () => {
    const onSet = vi.fn();
    render(<BlockPanel sections={[single, double]} busy={false} onSet={onSet} />);
    const a = screen.getByTestId("block-7");
    expect(within(a).getByText(/単線・5\.6 km/)).toBeTruthy();
    const sel = within(a).getByLabelText("A駅〜B駅 の閉塞方式") as HTMLSelectElement;
    // 設定していなければ「既定（…）」。単線では自動閉塞は選べない
    expect(sel.value).toBe("");
    expect(within(a).getByText("既定（単線自動閉塞）")).toBeTruthy();
    expect(within(a).queryByText("自動閉塞")).toBeNull();
    fireEvent.change(sel, { target: { value: "token" } });
    expect(onSet).toHaveBeenCalledWith({ key: 7, method: "token" });
    const b = screen.getByTestId("block-20");
    expect(within(b).getByText(/複線（この線は A駅 → C駅）/)).toBeTruthy();
    expect(within(b).getByText("既定（自動閉塞）")).toBeTruthy();
  });

  it("票券は授受時間を決められる。既定に戻せる", () => {
    const onSet = vi.fn();
    const token: SectionView = { ...single, method: "token", configured: true, exchange_s: 30 };
    render(<BlockPanel sections={[token]} busy={false} onSet={onSet} />);
    const input = screen.getByLabelText("A駅〜B駅 の授受時間");
    fireEvent.change(input, { target: { value: "900" } });
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(screen.getByText("授受時間は 0〜600 秒です。")).toBeTruthy();
    fireEvent.blur(input);
    expect(onSet).not.toHaveBeenCalled();
    fireEvent.change(input, { target: { value: "45" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onSet).toHaveBeenCalledWith({ key: 7, method: "token", exchange_s: 45 });
    fireEvent.change(screen.getByLabelText("A駅〜B駅 の閉塞方式"), { target: { value: "" } });
    expect(onSet).toHaveBeenLastCalledWith({ key: 7, method: null });
  });

  it("駅間区間がなければ案内、進路の詳細に駅間の閉塞", () => {
    render(<BlockPanel sections={[]} busy={false} onSet={() => undefined} />);
    expect(screen.getByText("この駅につながる駅間区間はありません。")).toBeTruthy();
    cleanup();
    render(
      <RouteInspector
        route={{
          index: 0,
          name: "出発1 → 閉塞2",
          entry: 1,
          exit: 2,
          kind: "main",
          length_m: 600,
          speed_kmh: 100,
          diverging: false,
          short_overlap: false,
          path: [],
          overlap: [],
          points: [],
          flank: [],
          tvds: ["1T"],
          overlap_tvds: [],
          stations: [1],
          conflicts: [],
          block: "A駅〜B駅（単線自動閉塞）",
        }}
        all={[]}
        onSelect={() => undefined}
      />,
    );
    expect(screen.getByText("A駅〜B駅（単線自動閉塞）")).toBeTruthy();
  });
});

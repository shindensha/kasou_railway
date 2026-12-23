// trace: T-505, T-506
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AdjustProgress } from "../ipc";

const stop = vi.hoisted(() => vi.fn(async (_keep: boolean) => true));
vi.mock("../ipc", async (orig) => {
  const m = await orig<typeof import("../ipc")>();
  return { ...m, api: { ...m.api, adjustStop: stop } };
});
const { AdjustControls, AdjustRunning, AdjustSummary, fmtSec } = await import("./AdjustPanel");

afterEach(cleanup);

describe("自動調整の設定（T-505）", () => {
  it("方針・方法・上限・変更の許可を送る", () => {
    const onRun = vi.fn();
    render(<AdjustControls disabled={false} onRun={onRun} />);
    const run = screen.getByRole("button", { name: "自動調整" });
    fireEvent.click(run);
    expect(onRun).toHaveBeenLastCalledWith({
      policy: "express_first",
      method: "auto",
      max_wait_s: 600,
      allow_new_stops: true,
      allow_origin_delay: true,
      allow_track_change: true,
      time_limit_s: 30,
    });
    fireEvent.change(screen.getByLabelText("調整の方針"), { target: { value: "min_delay" } });
    fireEvent.change(screen.getByLabelText("調整の方法"), { target: { value: "global" } });
    fireEvent.change(screen.getByLabelText("待機の上限"), { target: { value: "2.5" } });
    fireEvent.change(screen.getByLabelText("計算時間の上限"), { target: { value: "60" } });
    fireEvent.click(screen.getByLabelText("運転停車を足してよい"));
    fireEvent.click(screen.getByLabelText("番線を変えてよい"));
    fireEvent.click(run);
    expect(onRun).toHaveBeenLastCalledWith({
      policy: "min_delay",
      method: "global",
      max_wait_s: 150,
      allow_new_stops: false,
      allow_origin_delay: true,
      allow_track_change: false,
      time_limit_s: 60,
    });
    // 範囲の外の上限では押せない
    fireEvent.change(screen.getByLabelText("計算時間の上限"), { target: { value: "3" } });
    expect((run as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/5〜600 秒/)).toBeTruthy();
  });
});

describe("計算中の表示（T-506）", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    stop.mockClear();
  });
  afterEach(() => vi.useRealTimers());

  it("暫定解を順に出し、そこまでの案を使うか、やめるかを選べる", async () => {
    let now: AdjustProgress = { running: true, best: null, time_limit_s: 30 };
    const poll = vi.fn(async () => now);
    render(<AdjustRunning poll={poll} />);
    expect(screen.queryByRole("status")).toBeNull(); // すぐ終わる計算では出さない
    const tick = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
    await tick(900);
    const keep = () =>
      screen.getByRole("button", { name: "ここまでの案を使う" }) as HTMLButtonElement;
    expect(screen.getByRole("status").textContent).toContain("競合を順に調べています");
    expect(keep().disabled).toBe(true);
    const best = { j: 900, delay_s: 0, unplaced: 3, rounds: 10, elapsed_ms: 900 };
    now = { ...now, best };
    await tick(300);
    expect(screen.getByRole("status").textContent).toContain("まだ 3 本の列車が入りません");
    now = { ...now, best: { ...best, unplaced: 0, delay_s: 200, j: 213.04 } };
    await tick(900);
    const text = screen.getByRole("status").textContent!;
    expect(text).toContain("遅れの合計 3分20秒");
    expect(text).toContain("J = 213.0");
    expect(text).toContain("上限 30 秒");
    fireEvent.click(keep());
    expect(stop).toHaveBeenCalledWith(true);
    expect(keep().disabled).toBe(true);
  });

  it("前回の進捗取得が完了するまで多重にポーリングしない", async () => {
    let resolvePoll!: (p: AdjustProgress) => void;
    const poll = vi.fn(
      () =>
        new Promise<AdjustProgress>((r) => {
          resolvePoll = r;
        }),
    );
    render(<AdjustRunning poll={poll} />);
    const tick = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
    await tick(900);
    expect(poll).toHaveBeenCalledTimes(1);
    await act(async () => resolvePoll({ running: true, best: null, time_limit_s: 30 }));
    await tick(300);
    expect(poll).toHaveBeenCalledTimes(2);
  });
});

it("全体最適化の結果：最適・遅れ・止めた時点の案", () => {
  render(
    <AdjustSummary
      report={{
        solved: true,
        steps: ["列車 8091：終着が 2 分 50 秒 遅れる"],
        j: 206,
        changed: 2,
        reason: null,
        global: true,
        optimal: true,
        delay_s: 170,
        max_delay_s: 170,
        elapsed_ms: 1234,
        stopped: true,
        solver: "cp-sat",
        milps: 12,
      }}
      onClose={vi.fn()}
    />,
  );
  const t = screen.getByLabelText("自動調整の結果").textContent!;
  expect(t).toContain("全体最適化：列車 2 本を変更（J = 206.0、最適）");
  expect(t).toContain(
    "遅れの合計 2分50秒・最大 2分50秒、計算 1.2 秒（CP-SAT を 12 回使用）（途中で止めた時点の案）",
  );
  expect(fmtSec(59.6)).toBe("1分");
  expect(fmtSec(-5)).toBe("0秒");
  expect(fmtSec(Number.NaN)).toBe("0秒");
});

it("scrollIntoView が Promise を返すブラウザー（WebView2）でも、結果を閉じられる", () => {
  const orig = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = vi.fn(() => Promise.resolve()) as never;
  try {
    const report = {
      solved: true,
      steps: [],
      j: 1,
      changed: 1,
      reason: null,
      global: false,
      optimal: false,
      delay_s: 1,
      max_delay_s: 1,
      elapsed_ms: 1,
      stopped: false,
    };
    const v = render(<AdjustSummary report={report} onClose={vi.fn()} />);
    // 次の結果に替わるとき・消えるときに後片付けが走る
    v.rerender(<AdjustSummary report={{ ...report, changed: 2 }} onClose={vi.fn()} />);
    expect(screen.getByLabelText("自動調整の結果").textContent).toContain("2 本を変更");
    expect(() => v.unmount()).not.toThrow();
  } finally {
    Element.prototype.scrollIntoView = orig;
  }
});

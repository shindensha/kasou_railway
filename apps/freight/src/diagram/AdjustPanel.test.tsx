// trace: T-505, T-506, T-507, T-508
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
    // Ctrl+Shift+A でも実行できる
    onRun.mockClear();
    fireEvent.keyDown(window, { key: "A", ctrlKey: true, shiftKey: true });
    fireEvent.keyDown(window, { key: "a", ctrlKey: true });
    expect(onRun).toHaveBeenCalledTimes(1);
    // 範囲の外の上限では押せない
    fireEvent.change(screen.getByLabelText("計算時間の上限"), { target: { value: "3" } });
    expect((run as HTMLButtonElement).disabled).toBe(true);
    fireEvent.keyDown(window, { key: "A", ctrlKey: true, shiftKey: true });
    expect(onRun).toHaveBeenCalledTimes(1);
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
    expect(keep().disabled).toBe(false);
    now = { ...now, diagnosing: true };
    await tick(300);
    expect(screen.getByRole("status").textContent).toContain("原因と対策を調べています");
    expect(keep().disabled).toBe(true);
    now = { ...now, diagnosing: false };
    await tick(300);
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

it("秒の表示", () => {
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
    v.rerender(<AdjustSummary report={{ ...report, solved: false }} onClose={vi.fn()} />);
    expect(screen.getByLabelText("自動調整の結果").textContent).toContain("解けませんでした");
    expect(() => v.unmount()).not.toThrow();
  } finally {
    Element.prototype.scrollIntoView = orig;
  }
});

it("解けないとき：原因と対策の候補を出し、列車を押すと選べる（T-507）", () => {
  const onPick = vi.fn();
  const onFix = vi.fn();
  render(
    <AdjustSummary
      report={{
        solved: false,
        steps: [],
        j: null,
        changed: 0,
        reason: "いまの固定・待機の上限・変更の許可では、競合のないダイヤは作れません",
        global: true,
        diagnosis: {
          note: "ここに出したもののほかにも、解けない所があるかもしれません。",
          elapsed_ms: 12,
          conflicts: [
            {
              place: "A駅–B駅 間（単線）",
              at_ms: 36_120_000,
              trains: [
                { id: 1, number: "401" },
                { id: 2, number: "402" },
              ],
              causes: [
                "列車 401 の時刻の固定（A駅 10:00:00 発）",
                "列車 402 の時刻の固定（B駅 10:02:00 発）",
                "A駅–B駅 間は単線で、途中に交換できる所がない",
              ],
              minimal: true,
              fixes: [
                {
                  text: "列車 402 の時刻の固定を外す",
                  effect: "列車 402 がB駅を 10:05:00 発（3 分 遅れ）",
                  j: 180,
                  builds: false,
                  solves_all: true,
                  apply: [{ kind: "unpin", train: 2 }],
                },
                {
                  text: "A駅–B駅 間を複線にする",
                  effect: "遅れる列車はありません",
                  j: 0,
                  builds: true,
                  solves_all: false,
                  apply: null,
                },
              ],
            },
          ],
        },
      }}
      onClose={vi.fn()}
      onPick={onPick}
      onFix={onFix}
      relaxed={["待機の上限を 12 分にする"]}
    />,
  );
  const box = screen.getByLabelText("解決できない競合 1");
  expect(box.textContent).toContain("解決できない競合：A駅–B駅 間（単線）");
  const [causes, fixes] = [box.querySelectorAll("ul li"), box.querySelectorAll("ol li")];
  expect(causes).toHaveLength(3);
  expect(fixes[0]!.textContent).toBe(
    "列車 402 の時刻の固定を外す → 列車 402 がB駅を 10:05:00 発（3 分 遅れ）（J = 180.0）この対策で案を作る",
  );
  expect(fixes[1]!.textContent).toContain("建設が必要");
  expect(fixes[1]!.textContent).toContain("ほかの所にも対策が要ります");
  const all = screen.getByLabelText("自動調整の結果").textContent!;
  expect(all).toContain("ほかにも、解けない所があるかもしれません");
  expect(all).toContain("ダイヤは変えていません");
  fireEvent.click(screen.getByRole("button", { name: "402" }));
  expect(onPick).toHaveBeenCalledWith(2, 36_120_000);
  // 工事の要らない対策だけ、ボタンで当てられる（T-508）
  expect(all).toContain("当てた対策：待機の上限を 12 分にする（まだ足りません");
  const fix = screen.getAllByRole("button", { name: "この対策で案を作る" });
  expect(fix).toHaveLength(1);
  fireEvent.click(fix[0]!);
  expect(onFix).toHaveBeenCalledWith([{ kind: "unpin", train: 2 }]);
});

// trace: T-508
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DiagramView, Proposal, StopView, TrainView } from "../ipc";
import { drawDiagram, parseTime, type Ctx } from "./draw";
import { fmtShift, mergeRelax, overlay, sameTrains, trainDiff } from "./proposal";

const mocks = vi.hoisted(() => ({
  diagramView: vi.fn(),
  trainsAdjust: vi.fn(),
  proposalAccept: vi.fn(),
  proposalReject: vi.fn(),
  trainsShift: vi.fn(),
}));
vi.mock("../ipc", async (orig) => {
  const m = await orig<typeof import("../ipc")>();
  return { ...m, api: { ...m.api, ...mocks } };
});
const { useDiagramWorkspace } = await import("./useDiagramWorkspace");

afterEach(cleanup);
beforeEach(() => Object.values(mocks).forEach((m) => m.mockReset()));

const T = (s: string) => parseTime(s)!;
const clone = <X,>(v: X): X => JSON.parse(JSON.stringify(v));

function stop(station: number, name: string, kind: StopView["kind"], arr: string, dep: string) {
  return {
    station,
    station_name: name,
    kind,
    arr: arr ? T(arr) : null,
    dep: dep ? T(dep) : null,
    track: null,
    min_dwell_s: null,
    pinned: false,
    track_pinned: false,
    km: station,
  } as StopView;
}

function train(id: number, number: string, stops: StopView[]): TrainView {
  return {
    id,
    number,
    kind_id: 5,
    kind_name: "普通",
    color: "#1f6fb2",
    line_style: "solid",
    name: null,
    consist_id: 1,
    line_id: 1,
    reverse: false,
    margin_rate: 0.05,
    no_auto: false,
    down: true,
    on_line: true,
    stops,
  };
}

const t1 = train(1, "101", [
  stop(0, "A駅", "origin", "", "10:00:00"),
  stop(4, "B駅", "pass", "", "10:05:00"),
  stop(8, "C駅", "terminus", "10:10:00", ""),
]);
const t2 = train(2, "102", [
  stop(8, "C駅", "origin", "", "10:02:00"),
  stop(4, "B駅", "stop", "10:06:00", "10:07:00"),
  stop(0, "A駅", "terminus", "10:12:00", ""),
]);
const conflict = {
  kind: "section",
  label: "駅間競合",
  trains: [1, 2],
  numbers: ["101", "102"],
  start: T("10:05:00"),
  end: T("10:06:00"),
  overlap_ms: 60_000,
  place: "B駅–C駅",
  km_from: 4,
  km_to: 8,
} as unknown as DiagramView["conflicts"][number];

function view(seq: number, trains: TrainView[], conflicts = [conflict]): DiagramView {
  const st = (id: number, name: string, tracks: [number, string][]) => ({
    id,
    name,
    from_m: id * 1000,
    to_m: id * 1000 + 500,
    km: id,
    tracks,
  });
  return {
    seq,
    lines: [{ id: 1, name: "本線" }],
    line_id: 1,
    stations: [
      st(0, "A駅", []),
      st(4, "B駅", [
        [5, "1番線"],
        [6, "2番線"],
      ]),
      st(8, "C駅", []),
    ],
    kinds: [],
    consists: [],
    trains,
    marks: [],
    conflicts,
    warnings: [],
  };
}

const n1 = clone(t1);
Object.assign(n1.stops[1]!, {
  kind: "opstop",
  arr: T("10:05:20"),
  dep: T("10:07:30"),
  track: 6,
});
n1.stops[2]!.arr = T("10:12:30");
const n2 = clone(t2);
n2.stops[2]!.arr = T("10:11:00");

function proposal(id: number, trains: TrainView[], x: Partial<Proposal> = {}): Proposal {
  return {
    id,
    line_id: 1,
    title: "急行列車優先・局所修復",
    recommended: id === 1,
    relaxed: [],
    metrics: {
      j: 213 * id,
      delay_s: 150,
      max_delay_s: 150,
      extra_dwell_s: 130,
      new_stops: 1,
      track_changes: 1,
      changed: trains.length,
    },
    late: { 1: 150_000 },
    report: {
      solved: true,
      steps: ["B駅–C駅：102 を先に通す"],
      j: 213,
      changed: 2,
      reason: null,
      optimal: true,
      elapsed_ms: 1234,
      solver: "cp-sat",
      milps: 12,
    },
    trains,
    marks: [],
    conflicts: [],
    ...x,
  };
}

describe("変更案の計算（T-508）", () => {
  it("列車の変更点を、駅の順に旧→新で出す", () => {
    const v = view(1, [t1, t2]);
    expect(trainDiff(t1, n1, v.stations)).toEqual([
      "B駅：運転停車を足す、10:05:20 着、10:05:00 → 10:07:30 発（+2分30秒）、1番線 → 2番線",
      "C駅：10:10:00 → 10:12:30 着（+2分30秒）",
    ]);
    const pinned = clone(t2);
    pinned.no_auto = true;
    pinned.stops[0]!.pinned = true;
    pinned.stops[1]!.track_pinned = true;
    expect(trainDiff(pinned, t2, v.stations)).toEqual([
      "「自動調整で変えない」を外す",
      "C駅：時刻の固定を外す",
      "B駅：番線の固定を外す",
    ]);
    expect(trainDiff(t1, t1, v.stations)).toEqual([]);
    expect([fmtShift(-60_000), fmtShift(15_000), fmtShift(-100), fmtShift(Number.NaN)]).toEqual([
      "−1分",
      "+15秒",
      "+0秒",
      "+0秒",
    ]);
    expect(
      mergeRelax(
        [{ kind: "max_wait", s: 600 }, { kind: "allow_new_stops" }, { kind: "unpin", train: 1 }],
        [
          { kind: "max_wait", s: 900 },
          { kind: "allow_new_stops" },
          { kind: "unpin", train: 1 },
          { kind: "unpin", train: 2 },
        ],
      ),
    ).toEqual([
      { kind: "max_wait", s: 900 },
      { kind: "allow_new_stops" },
      { kind: "unpin", train: 1 },
      { kind: "unpin", train: 2 },
    ]);
  });

  it("今のダイヤが案の前提と同じかを、中身で比べる", () => {
    expect(sameTrains([t1, t2], clone([t1, t2]))).toBe(true);
    expect(sameTrains([t1, t2], [n1, t2])).toBe(false);
    expect(sameTrains([t1, t2], [t1])).toBe(false);
  });

  it("選んだ列車だけを置き換え、変わる前のスジを灰色で先に描く", () => {
    const v = view(1, [t1, t2]);
    const p = proposal(1, [n1, n2]);
    const all = overlay(v, p, new Set([1, 2]));
    expect(all.view.trains).toEqual([n1, n2]);
    expect(all.view.conflicts).toEqual([]);
    expect(all.ghosts).toEqual([t1, t2]);
    const one = overlay(v, p, new Set([1]));
    expect(one.view.trains).toEqual([n1, t2]);
    expect(one.ghosts).toEqual([t1]);
    const colors: string[] = [];
    const ctx = new Proxy(
      { strokeStyle: "" },
      {
        get: (o, k) =>
          k === "stroke" ? () => colors.push(o.strokeStyle) : k in o ? o.strokeStyle : () => 0,
      },
    ) as unknown as Ctx;
    const vp = { t0: T("9:58"), t1: T("10:15"), width: 900, height: 420 };
    drawDiagram(ctx, one.view, vp, { ghosts: one.ghosts });
    const at = colors.indexOf("#1f6fb2");
    expect(colors[at - 1]).toBe("#9e9e9e");
    expect(colors.filter((c) => c === "#1f6fb2")).toHaveLength(2);
  });
});

describe("変更案の比較・採用・却下（T-508）", () => {
  function Host() {
    const w = useDiagramWorkspace(true, true);
    return (
      <>
        {w.right}
        {w.center}
        {w.dock}
        <button type="button" onClick={w.refresh}>
          読み直す
        </button>
      </>
    );
  }
  const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))));
  const press = async (name: string | RegExp) => {
    fireEvent.click(screen.getByRole("button", { name }));
    await flush();
  };
  const canvas = () => screen.getByLabelText("運行図表").dataset;
  const enabled = (name: string | RegExp) =>
    !(screen.getByRole("button", { name }) as HTMLButtonElement).disabled;
  const start = async () => {
    mocks.diagramView.mockResolvedValue(view(1, [t1, t2]));
    mocks.trainsAdjust.mockResolvedValue({
      report: proposal(1, []).report,
      proposals: [
        proposal(1, [n1, n2]),
        proposal(2, [n2], { title: "先着列車優先・局所修復", conflicts: [conflict] }),
      ],
      pick: 1,
      relaxed: [],
    });
    render(<Host />);
    await flush();
    await press("自動調整");
  };

  it("案を表で比べ、図に重ね、採用するまで何も書き込まない", async () => {
    await start();
    expect(mocks.trainsAdjust.mock.calls[0]![0]).toMatchObject({ line_id: 1, relax: [] });
    const table = screen.getByLabelText("変更案の比較").textContent!;
    expect(table).toContain("案1 ★推奨急行列車優先・局所修復213.02分30秒");
    expect(table).toContain("先着列車優先");
    expect(screen.getByLabelText("変更案").textContent).toContain("CP-SAT を 12 回使用");
    expect(canvas()).toMatchObject({ ghosts: "2", conflicts: "0" });
    // 重ねている間はスジをつかめない
    expect(canvas().grabMove).toBeUndefined();
    await press("案2");
    expect(canvas()).toMatchObject({ ghosts: "1", conflicts: "1" });
    fireEvent.click(screen.getByLabelText("図に重ねる"));
    expect(canvas().ghosts).toBeUndefined();
    expect(mocks.proposalAccept).not.toHaveBeenCalled();
    await press("案1");
    mocks.proposalAccept.mockResolvedValue(view(2, [n1, n2], []));
    await press("案1を採用");
    expect(mocks.proposalAccept).toHaveBeenCalledWith({ id: 1, trains: null });
    expect(screen.queryByLabelText("変更案")).toBeNull();
    expect(screen.getByText("競合はありません。")).toBeTruthy();
    expect(canvas().ghosts).toBeUndefined();
  });

  it("選んだ列車だけ採用できる", async () => {
    await start();
    expect(enabled(/本だけ採用/)).toBe(false);
    fireEvent.click(screen.getByLabelText("すべての列車"));
    expect(enabled("選んだ 0 本だけ採用")).toBe(false);
    fireEvent.click(screen.getByLabelText("列車 102 を採用"));
    expect(canvas().ghosts).toBe("1");
    mocks.proposalAccept.mockResolvedValue(view(2, [t1, n2]));
    await press("選んだ 1 本だけ採用");
    expect(mocks.proposalAccept).toHaveBeenCalledWith({ id: 1, trains: [2] });
    expect(screen.getByRole("tab", { name: "競合（1）" })).toBeTruthy();
  });

  it("却下すると次の案へ移り、すべて却下すると元の表示に戻る", async () => {
    await start();
    mocks.proposalReject.mockResolvedValueOnce([proposal(2, [n2])]);
    await press("案1を却下");
    expect(mocks.proposalReject).toHaveBeenCalledWith(1);
    expect(screen.getByRole("tab", { name: "変更案（1）" })).toBeTruthy();
    mocks.proposalReject.mockResolvedValueOnce([]);
    await press("案1を却下");
    expect(mocks.proposalReject).toHaveBeenLastCalledWith(2);
    expect(screen.queryByRole("tab", { name: /変更案/ })).toBeNull();
    expect(canvas()).toMatchObject({ conflicts: "1" });
    expect(mocks.diagramView).toHaveBeenCalledTimes(1);
  });

  it("案を作った後にダイヤが変わったら採用できず、戻せば採用できる", async () => {
    await start();
    mocks.diagramView.mockResolvedValue(view(2, [n1, clone(t2)]));
    await press("読み直す");
    expect(enabled("案1を採用")).toBe(false);
    expect(screen.getByText(/案を作った後にダイヤが変わった/)).toBeTruthy();
    expect(canvas().ghosts).toBeUndefined();
    mocks.diagramView.mockResolvedValue(view(3, clone([t1, t2])));
    await press("読み直す");
    expect(enabled("案1を採用")).toBe(true);
  });

  it("解けないときは対策を足しながら計算し直す", async () => {
    mocks.diagramView.mockResolvedValue(view(1, [t1, t2]));
    const failed = (apply: unknown) => ({
      report: {
        solved: false,
        steps: [],
        j: null,
        changed: 0,
        reason: "作れません",
        diagnosis: {
          note: null,
          elapsed_ms: 1,
          conflicts: [
            {
              place: "B駅",
              at_ms: null,
              trains: [],
              causes: [],
              minimal: true,
              fixes: [
                { text: "対策", effect: "なし", j: 1, builds: false, solves_all: false, apply },
              ],
            },
          ],
        },
      },
      proposals: [],
      pick: null,
      relaxed: [],
    });
    const a = { kind: "unpin", train: 1 };
    const b = { kind: "max_wait", s: 720 };
    mocks.trainsAdjust.mockResolvedValueOnce(failed([a])).mockResolvedValueOnce(failed([b]));
    render(<Host />);
    await flush();
    await press("自動調整");
    await press("この対策で案を作る");
    expect(mocks.trainsAdjust.mock.calls[1]![0]).toMatchObject({ relax: [a], method: "auto" });
    mocks.trainsAdjust.mockResolvedValueOnce({
      report: proposal(1, []).report,
      proposals: [proposal(1, [n1], { relaxed: ["対策"] })],
      pick: 1,
      relaxed: ["対策"],
    });
    await press("この対策で案を作る");
    expect(mocks.trainsAdjust.mock.calls[2]![0]).toMatchObject({ relax: [a, b] });
    expect(screen.getByText("この案の前提：対策")).toBeTruthy();
    expect(screen.queryByLabelText("自動調整の結果")).toBeNull();
  });

  it("既存の案がある状態で再実行が解けなかったら、図の重ね表示を外して競合を見せる", async () => {
    await start();
    expect(canvas()).toMatchObject({ ghosts: "2", conflicts: "0" });
    mocks.trainsAdjust.mockResolvedValueOnce({
      report: {
        solved: false,
        steps: [],
        j: null,
        changed: 0,
        reason: "作れません",
        diagnosis: { note: null, elapsed_ms: 1, conflicts: [] },
      },
      proposals: [proposal(1, [n1, n2])],
      pick: null,
      relaxed: [],
    });
    await press("自動調整");
    expect(screen.getByLabelText("自動調整の結果")).toBeTruthy();
    expect(canvas().ghosts).toBeUndefined();
    expect(canvas().conflicts).toBe("1");
    expect(screen.getByRole("tab", { name: "変更案（1）" })).toBeTruthy();
  });
});

// trace: T-405, T-502, T-401, T-402
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DiagramView, TrainInput, TrainView } from "../ipc";
import {
  drawDiagram,
  fitWindow,
  fmtTime,
  hitTrain,
  HOUR,
  layout,
  MARGIN,
  MINUTE,
  parseTime,
  trainPoints,
  visibleTrains,
  type Ctx,
  type Viewport,
} from "./draw";
import { TrainForm } from "./TrainForm";
import { AdjustSummary } from "./AdjustPanel";
import { ConflictList } from "./useDiagramWorkspace";

afterEach(cleanup);

/** 呼ばれた描画命令を数える文脈 */
function recorder() {
  const calls: Record<string, number> = {};
  const texts: string[] = [];
  const f =
    (name: string) =>
    (...a: unknown[]) => {
      calls[name] = (calls[name] ?? 0) + 1;
      if (name === "fillText") texts.push(String(a[0]));
    };
  const ctx = {
    beginPath: f("beginPath"),
    moveTo: f("moveTo"),
    lineTo: f("lineTo"),
    stroke: f("stroke"),
    fill: f("fill"),
    arc: f("arc"),
    fillRect: f("fillRect"),
    clearRect: f("clearRect"),
    fillText: f("fillText"),
    setLineDash: f("setLineDash"),
    closePath: f("closePath"),
    save: f("save"),
    restore: f("restore"),
    rect: f("rect"),
    clip: f("clip"),
    strokeStyle: "",
    fillStyle: "",
    lineWidth: 1,
    font: "",
    textAlign: "left",
    textBaseline: "alphabetic",
    globalAlpha: 1,
  } as unknown as Ctx;
  return { ctx, calls, texts };
}

const T = (s: string) => parseTime(s)!;

function train(
  id: number,
  number: string,
  down: boolean,
  times: [number, number, number][],
): TrainView {
  // times: [km, arr, dep]
  return {
    id,
    number,
    kind_id: 3,
    kind_name: "専用貨物",
    color: "#2c3e50",
    line_style: "dashdot",
    name: null,
    consist_id: 1,
    line_id: 1,
    reverse: !down,
    margin_rate: 0.05,
    down,
    on_line: true,
    stops: times.map(([km, a, d], i) => ({
      station: Math.round(km),
      station_name: `駅${Math.round(km)}`,
      kind: i === 0 ? "origin" : i === times.length - 1 ? "terminus" : a === d ? "pass" : "opstop",
      arr: i === 0 ? null : a,
      dep: i === times.length - 1 ? null : d,
      track: null,
      min_dwell_s: null,
      km,
    })),
  };
}

const base: DiagramView = {
  lines: [{ id: 1, name: "本線" }],
  line_id: 1,
  stations: [
    { id: 0, name: "A駅", from_m: 0, to_m: 600, km: 0.3, tracks: [[1, "1番線"]] },
    {
      id: 4,
      name: "B駅",
      from_m: 3700,
      to_m: 5300,
      km: 4.5,
      tracks: [
        [5, "1番線"],
        [6, "2番線"],
      ],
    },
    { id: 8, name: "C駅", from_m: 8400, to_m: 9000, km: 8.7, tracks: [[9, "1番線"]] },
  ],
  kinds: [
    {
      id: 3,
      name: "専用貨物",
      color: "#2c3e50",
      line_style: "dashdot",
      priority: 2,
      default_stop_rule: "ends",
      is_freight: true,
    },
    {
      id: 5,
      name: "普通",
      color: "#2c6fbb",
      line_style: "solid",
      priority: 1,
      default_stop_rule: "all",
      is_freight: false,
    },
  ],
  consists: [[1, "見本：コンテナ列車"]],
  trains: [
    train(1, "8091", true, [
      [0.3, T("10:00"), T("10:00")],
      [4.5, T("10:04"), T("10:04")],
      [8.7, T("10:08"), T("10:08")],
    ]),
    train(2, "8092", false, [
      [8.7, T("10:01"), T("10:01")],
      [4.5, T("10:03"), T("10:06")],
      [0.3, T("10:10"), T("10:10")],
    ]),
  ],
  marks: [{ kind: "cross", station: 4, km: 4.5, t: T("10:04"), trains: [1, 2] }],
  conflicts: [
    {
      kind: "opposing",
      label: "対向競合",
      trains: [2, 1],
      numbers: ["8092", "8091"],
      start: T("10:04:30"),
      end: T("10:06:00"),
      overlap_ms: 90_000,
      place: "B駅–C駅",
      km_from: 5.3,
      km_to: 8.4,
    },
  ],
  warnings: [],
};

const vp: Viewport = { t0: T("9:50"), t1: T("10:20"), width: 900, height: 400 };

describe("運行図表の描画（T-405）", () => {
  it("時刻の書式と読み取り", () => {
    expect(fmtTime(T("10:04:30"))).toBe("10:04:30");
    expect(fmtTime(T("25:30"))).toBe("25:30");
    expect(fmtTime(T("9:05"), true)).toBe("9:05:00");
    expect(fmtTime(-15 * MINUTE)).toBe("-0:15");
    expect(fmtTime(-10_000)).toBe("-0:00:10");
    expect(parseTime("10:4")).toBeNull();
    expect(parseTime("48:00")).toBeNull();
  });

  it("駅をキロ程に、時刻を横に並べ、スジ・交換の印・競合を描く", () => {
    const L = layout(base, vp);
    expect(L.y(0.3)).toBeLessThan(L.y(4.5));
    expect(L.x(T("10:00"))).toBeLessThan(L.x(T("10:10")));
    expect(Math.round(L.t(L.x(T("10:05"))))).toBe(T("10:05"));
    // 停車は着と発の2点（水平線分）
    expect(trainPoints(base.trains[1]!)).toHaveLength(4);
    const r = recorder();
    expect(drawDiagram(r.ctx, base, vp, { selected: 1 })).toBe(2);
    for (const s of ["A駅 0.3", "B駅 4.5", "C駅 8.7", "8091", "8092", "10:00"]) {
      expect(r.texts).toContain(s);
    }
    expect(r.calls.arc).toBe(1); // 交換の○
    expect(r.calls.fillRect).toBeGreaterThanOrEqual(2); // 背景と競合の帯
    expect(r.calls.clip).toBe(1);
    expect(r.calls.save).toBe(1);
    expect(r.calls.restore).toBe(1);
    // 表示時間帯外の交換印・競合は描かない
    const offVp: Viewport = { t0: T("12:00"), t1: T("13:00"), width: 900, height: 400 };
    const r2 = recorder();
    expect(drawDiagram(r2.ctx, base, offVp)).toBe(0);
    expect(r2.calls.arc ?? 0).toBe(0);
    expect(r2.calls.fillRect).toBe(1); // 背景だけ
  });

  it("クリックした所に近いスジを選ぶ", () => {
    const L = layout(base, vp);
    const x = L.x(T("10:02"));
    const y = L.y(0.3 + (4.5 - 0.3) / 2);
    expect(hitTrain(base, vp, x, y)).toBe(1);
    expect(hitTrain(base, vp, 5, 5)).toBeNull();
    // 駅名欄（プロット領域の左外）はスジがはみ出していても当たらない
    const shiftedVp: Viewport = { t0: T("10:03"), t1: T("10:33"), width: 900, height: 400 };
    const Ls = layout(base, shiftedVp);
    const lx = Ls.x(T("10:02"));
    expect(lx).toBeLessThan(MARGIN.left);
    expect(hitTrain(base, shiftedVp, lx, Ls.y(2.4))).toBeNull();
    const [a, b] = fitWindow(base);
    expect(a).toBe(T("9:45"));
    expect(b).toBe(T("10:45")); // 30 分より短いときは 30 分＋前後 15 分
    // 0:00 発の列車でも左端が負にならない
    const early = {
      ...base,
      trains: [
        train(9, "1", true, [
          [0.3, 0, 0],
          [8.7, 10 * MINUTE, 10 * MINUTE],
        ]),
      ],
    };
    expect(fitWindow(early)[0]).toBe(0);
  });

  it("5,000 本でも表示の時間帯だけを描き、1回の描画は 1 フレームの目安に収まる", () => {
    const many: TrainView[] = [];
    for (let i = 0; i < 5000; i++) {
      const t0 = 5 * HOUR + i * 12_000; // 5:00 から 12 秒おき（約 16.7 時間）
      many.push(
        train(i + 10, String(i), i % 2 === 0, [
          [0.3, t0, t0],
          [4.5, t0 + 4 * MINUTE, t0 + 5 * MINUTE],
          [8.7, t0 + 9 * MINUTE, t0 + 9 * MINUTE],
        ]),
      );
    }
    const v = { ...base, trains: many, marks: [], conflicts: [] };
    const w: Viewport = { t0: 8 * HOUR, t1: 10 * HOUR, width: 1400, height: 700 };
    const vis = visibleTrains(v, w);
    expect(vis.length).toBeGreaterThan(500);
    expect(vis.length).toBeLessThan(1000);
    const r = recorder();
    const start = performance.now();
    for (let k = 0; k < 10; k++) drawDiagram(r.ctx, v, w);
    const per = (performance.now() - start) / 10;
    // 描画命令を組み立てる時間（実機の描画は GPU）。60fps の 16.7 ms を目安、テストの環境差を見て 50 ms
    expect(per).toBeLessThan(50);
    // 多いときは列車番号のラベルを省く
    expect(r.texts.filter((s) => /^\d+$/.test(s)).length).toBe(0);
  });
});

describe("列車の作成（T-401・T-402）", () => {
  it("始発・終着・発車時刻・途中駅の扱いと番線を送る", () => {
    const onSave = vi.fn();
    render(<TrainForm view={base} train={null} busy={false} onSave={onSave} />);
    const make = screen.getByRole("button", { name: "列車を作る" }) as HTMLButtonElement;
    expect(make.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("列車番号"), { target: { value: "8093" } });
    fireEvent.change(screen.getByLabelText("発車時刻"), { target: { value: "11:30" } });
    // 専用貨物の既定は通過
    expect((screen.getByLabelText("B駅 の扱い") as HTMLSelectElement).value).toBe("pass");
    fireEvent.change(screen.getByLabelText("B駅 の扱い"), { target: { value: "opstop" } });
    fireEvent.change(screen.getByLabelText("B駅 の番線"), { target: { value: "6" } });
    fireEvent.change(screen.getByLabelText("B駅 の停車時間"), { target: { value: "300" } });
    expect(make.disabled).toBe(false);
    fireEvent.click(make);
    const t = onSave.mock.calls[0]![0] as TrainInput;
    expect(t).toMatchObject({
      number: "8093",
      kind_id: 3,
      consist_id: 1,
      line_id: 1,
      reverse: false,
      from_station: 0,
      to_station: 8,
      dep_ms: T("11:30"),
      margin_rate: 0.05,
    });
    expect(t.stops).toEqual([{ station: 4, kind: "opstop", track: 6, min_dwell_s: 300 }]);
  });

  it("変更では時刻表で固定した時刻と列車名を、発車をずらした分だけずらして保つ（T-404）", () => {
    const onSave = vi.fn();
    const t = train(1, "8091", true, [
      [0.3, T("10:00"), T("10:00")],
      [4.5, T("10:04"), T("10:06")],
      [8.7, T("10:12"), T("10:12")],
    ]);
    t.name = "石油";
    t.stops.forEach((x, i) => (x.station = [0, 4, 8][i]!));
    t.stops[1]!.kind = "stop";
    t.stops[1]!.pinned = true;
    t.stops[2]!.pinned = true;
    render(<TrainForm view={base} train={t} busy={false} onSave={onSave} />);
    fireEvent.change(screen.getByLabelText("発車時刻"), { target: { value: "10:01" } });
    fireEvent.click(screen.getByRole("button", { name: "列車を保存" }));
    const x = onSave.mock.calls[0]![0] as TrainInput;
    expect(x.name).toBe("石油");
    expect(x.stops).toEqual([
      { station: 4, kind: "stop", track: null, min_dwell_s: null, pinned_ms: T("10:07") },
      { station: 8, pinned_ms: T("10:13") },
    ]);
  });

  it("変更で終着駅を元の途中駅に変えたときは、途中駅の固定時刻を終着へ引き継がない（T-404）", () => {
    const onSave = vi.fn();
    const t = train(1, "8091", true, [
      [0.3, T("10:00"), T("10:00")],
      [4.5, T("10:04"), T("10:06")],
      [8.7, T("10:12"), T("10:12")],
    ]);
    t.stops.forEach((x, i) => (x.station = [0, 4, 8][i]!));
    t.stops[1]!.kind = "stop";
    t.stops[1]!.pinned = true;
    render(<TrainForm view={base} train={t} busy={false} onSave={onSave} />);
    fireEvent.change(screen.getByLabelText("終着駅"), { target: { value: "4" } });
    fireEvent.click(screen.getByRole("button", { name: "列車を保存" }));
    const x = onSave.mock.calls[0]![0] as TrainInput;
    expect(x.to_station).toBe(4);
    expect(x.stops).toEqual([]);
  });

  it("上りで駅の順が逆なら作れない", () => {
    render(<TrainForm view={base} train={null} busy={false} onSave={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("列車番号"), { target: { value: "1" } });
    fireEvent.click(screen.getByLabelText(/上り/));
    expect(screen.getByText(/順が向きと合いません/)).toBeTruthy();
    expect((screen.getByRole("button", { name: "列車を作る" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.change(screen.getByLabelText("始発駅"), { target: { value: "8" } });
    fireEvent.change(screen.getByLabelText("終着駅"), { target: { value: "0" } });
    expect((screen.getByRole("button", { name: "列車を作る" }) as HTMLButtonElement).disabled).toBe(
      false,
    );
  });

  it("不正な停車時間・空の余裕率・別路線の編集では保存できない", () => {
    const onSave = vi.fn();
    render(<TrainForm view={base} train={null} busy={false} onSave={onSave} />);
    const make = screen.getByRole("button", { name: "列車を作る" }) as HTMLButtonElement;
    fireEvent.change(screen.getByLabelText("列車番号"), { target: { value: "8099" } });
    expect(make.disabled).toBe(false);
    // 停車時間に非数・負数・小数を入れると無効
    for (const bad of ["abc", "-10", "12.5"]) {
      fireEvent.change(screen.getByLabelText("B駅 の停車時間"), { target: { value: bad } });
      expect(make.disabled).toBe(true);
    }
    fireEvent.change(screen.getByLabelText("B駅 の停車時間"), { target: { value: "60" } });
    expect(make.disabled).toBe(false);
    // 余裕率が空なら無効
    fireEvent.change(screen.getByLabelText("余裕率"), { target: { value: "" } });
    expect(make.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("余裕率"), { target: { value: "5" } });
    expect(make.disabled).toBe(false);
    cleanup();
    // 別路線の列車を表示中の路線で編集しようとしても保存不可
    const otherLineTrain = { ...base.trains[0]!, line_id: 99 };
    render(<TrainForm view={base} train={otherLineTrain} busy={false} onSave={onSave} />);
    expect(screen.getByText(/別の路線です/)).toBeTruthy();
    expect((screen.getByRole("button", { name: "列車を保存" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });
});

describe("競合の一覧（T-502 の警告表示）", () => {
  it("種類・列車・場所・時刻・重なりを出し、選ぶとその列車と時刻へ", () => {
    const onPick = vi.fn();
    render(<ConflictList view={base} onPick={onPick} />);
    expect(screen.getByText("対向競合")).toBeTruthy();
    expect(screen.getByText("B駅–C駅")).toBeTruthy();
    expect(screen.getByText("10:04:30〜10:06:00")).toBeTruthy();
    expect(screen.getByText("90 秒")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "8092 × 8091" }));
    expect(onPick).toHaveBeenCalledWith(1, T("10:04:30"));
    cleanup();
    render(<ConflictList view={{ ...base, conflicts: [] }} onPick={onPick} />);
    expect(screen.getByText("競合はありません。")).toBeTruthy();
  });
});

describe("自動調整の結果（T-503・T-504）", () => {
  it("採った案と比べた J、解けないときは理由を出す", () => {
    const onClose = vi.fn();
    render(
      <AdjustSummary
        report={{
          solved: true,
          steps: ["B駅–C駅：8092 を先に通し、8091 が待つ（8092 先 J=213.0、8091 先 J=450.0）"],
          j: 213,
          changed: 1,
          reason: null,
        }}
        onClose={onClose}
      />,
    );
    expect(screen.getByText(/列車 1 本を変更/)).toBeTruthy();
    expect(screen.getByText(/J = 213.0/)).toBeTruthy();
    expect(screen.getByText(/8091 が待つ/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "閉じる" }));
    expect(onClose).toHaveBeenCalled();
    cleanup();
    render(
      <AdjustSummary
        report={{ solved: false, steps: [], j: null, changed: 0, reason: "反復の上限に達しました" }}
        onClose={onClose}
      />,
    );
    expect(screen.getByText(/解けませんでした/)).toBeTruthy();
    expect(screen.getByText("反復の上限に達しました")).toBeTruthy();
    expect(screen.queryByRole("list")).toBeNull();
  });
});

// trace: T-301, T-304, T-307, FT-002
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ConsistView, RunView, TypeView, UnitView } from "../ipc";
import { ConsistEditor } from "./ConsistEditor";
import { RunChart } from "./RunChart";
import { RunPanel } from "./RunPanel";
import { BLANK_TYPE, TypeEditor } from "./TypeEditor";
import { UnitsPanel } from "./UnitsPanel";

afterEach(cleanup);

const slot = (unit: number, code: string, category: "loco" | "wagon", load_t = 0) => ({
  unit,
  code,
  reversed: false,
  load_t,
  type_id: category === "loco" ? 1 : 2,
  type_name: category === "loco" ? "EF-A形" : "コキA形",
  category,
  length_m: category === "loco" ? 18 : 20.4,
  payload_limit_t: category === "loco" ? 0 : 40.7,
});

const consist: ConsistView = {
  id: 1,
  name: "試験列車",
  slots: [slot(10, "EF 1", "loco"), slot(20, "コキ 1", "wagon", 20), slot(21, "コキ 2", "wagon")],
  summary: {
    length_m: 58.8,
    cars: 3,
    mass_t: 158.8,
    hauled_t: 58.8,
    max_speed_kmh: 110,
    start_force_kn: 330,
    start_accel_kmhps: 6,
    brake_decel_kmhps: 3,
    gauges: [1067],
  },
  issues: [],
};

const types: TypeView[] = [
  {
    id: 2,
    data: { ...BLANK_TYPE, name: "コキA形" },
    length_m: 20.4,
    rated_mass_t: 59.6,
    payload_limit_t: 40.7,
    units: 3,
  },
];

const free: UnitView[] = [
  {
    id: 22,
    code: "コキ 3",
    type_id: 2,
    type_name: "コキA形",
    category: "wagon",
    consist_id: null,
    odometer_km: 0,
  },
];

function editor(c: ConsistView = consist) {
  const h = {
    onSave: vi.fn(),
    onSplit: vi.fn(),
    onCouple: vi.fn(),
    onTurn: vi.fn(),
    onDelete: vi.fn(),
  };
  render(
    <ConsistEditor
      consist={c}
      freeUnits={free}
      others={[{ ...consist, id: 2, name: "B" }]}
      types={types}
      busy={false}
      {...h}
    />,
  );
  return h;
}

describe("編成の編集（CR-01・FT-002・T-307）", () => {
  it("並べ替え・向き・積載・車両の出し入れをまとめて保存する", () => {
    const h = editor();
    const save = screen.getByRole("button", { name: "保存" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    // 最後尾の貨車を前へ、向きを変え、積載を入れる
    fireEvent.click(screen.getByRole("button", { name: "コキ 2 を前へ" }));
    fireEvent.click(screen.getByRole("button", { name: "コキ 2 の向きを変える" }));
    fireEvent.change(screen.getByLabelText("コキ 2 の積載"), { target: { value: "30.5" } });
    // 編成に入っていない個体を後ろに足し、先頭のコキ 1 を外す
    fireEvent.change(screen.getByLabelText("足す個体"), { target: { value: "22" } });
    fireEvent.click(screen.getByRole("button", { name: "後ろに足す" }));
    fireEvent.click(screen.getByRole("button", { name: "コキ 1 を外す" }));
    expect(screen.getByTestId("car-1").textContent).toContain("逆向き");
    // 変更中は切り離し・連結・反転ができない
    expect(
      (screen.getByRole("button", { name: "1 両目の後ろで切り離す" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect((screen.getByRole("button", { name: "向きを反転" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.click(save);
    expect(h.onSave).toHaveBeenCalledWith({
      id: 1,
      name: "試験列車",
      slots: [
        { unit: 10, reversed: false, load_t: 0 },
        { unit: 21, reversed: true, load_t: 30.5 },
        { unit: 22, reversed: false, load_t: 0 },
      ],
    });
  });

  it("積みすぎは保存できない。保存済みなら切り離し・連結ができる", () => {
    const h = editor();
    fireEvent.change(screen.getByLabelText("コキ 1 の積載"), { target: { value: "41" } });
    expect((screen.getByRole("button", { name: "保存" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "変更を捨てる" }));
    fireEvent.click(screen.getByRole("button", { name: "2 両目の後ろで切り離す" }));
    expect(h.onSplit).toHaveBeenCalledWith(2);
    fireEvent.change(screen.getByLabelText("連結する編成"), { target: { value: "2" } });
    fireEvent.click(screen.getByRole("button", { name: "後ろに連結" }));
    expect(h.onCouple).toHaveBeenCalledWith(2, false);
    expect(screen.getByLabelText("編成の性能").textContent).toContain("被牽引 58.8 t");
  });
});

describe("編成エディタの並べ替えと検査（FT-303・FT-305）", () => {
  it("ドラッグ＆ドロップで並べ替えて保存する", () => {
    const h = editor();
    const from = screen.getByTestId("car-2");
    const to = screen.getByTestId("car-1");
    fireEvent.dragStart(from);
    fireEvent.dragOver(to);
    expect(to.className).toContain("is-drop");
    // カード内の子要素へ移っただけではハイライトが消えない
    fireEvent(
      to,
      new MouseEvent("dragleave", { bubbles: true, relatedTarget: to.querySelector("strong") }),
    );
    expect(to.className).toContain("is-drop");
    // カードの外へ出るとハイライトが消える
    fireEvent(to, new MouseEvent("dragleave", { bubbles: true, relatedTarget: from }));
    expect(to.className).not.toContain("is-drop");
    fireEvent.dragOver(to);
    fireEvent.drop(to);
    expect(screen.getByTestId("car-1").textContent).toContain("コキ 2");
    expect(screen.getByLabelText("連結の検査").textContent).toContain("保存すると");
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    expect(h.onSave.mock.calls[0]![0].slots.map((x: { unit: number }) => x.unit)).toEqual([
      10, 21, 20,
    ]);
  });

  it("規則違反の両を赤枠にし、危険物・換算両数・違反と注意を出す", () => {
    const bad: ConsistView = {
      ...consist,
      conversion: 6.5,
      slots: [
        consist.slots[0]!,
        { ...consist.slots[1]!, symbol: "タキ", hazmat: "3", violation: true },
        { ...consist.slots[2]!, symbol: "コキ" },
      ],
      rules: [
        {
          severity: "error",
          rule: "hazmat_loco",
          positions: [1],
          message: "2 両目の危険物（区分 3）が機関車と隣り合っています（間に1両以上はさむ）",
        },
        {
          severity: "warning",
          rule: "rear_heavy",
          positions: [2],
          message: "重い貨車が後ろに寄っています",
        },
      ],
    };
    editor(bad);
    const car = screen.getByTestId("car-1");
    expect(car.className).toContain("is-violation");
    expect(car.getAttribute("aria-invalid")).toBe("true");
    expect(car.textContent).toContain("危3");
    expect(screen.getByTestId("car-2").className).toContain("is-warning");
    const box = screen.getByLabelText("連結の検査").textContent ?? "";
    expect(box).toContain("規則違反：2 両目の危険物");
    expect(box).toContain("注意：重い貨車");
    expect(box).toContain("E-TT-507");
    expect(screen.getByLabelText("編成の性能").textContent).toContain("換算両数6.5 両");
    // 並べ替え中は古い検査結果の赤枠を出さない
    fireEvent.click(screen.getByRole("button", { name: "コキ 2 を前へ" }));
    expect(screen.getByTestId("car-2").className).not.toContain("is-violation");
  });

  it("違反がなければ「問題ありません」", () => {
    editor({ ...consist, rules: [] });
    expect(screen.getByLabelText("連結の検査").textContent).toContain("問題ありません");
  });
});

describe("個体（T-307）", () => {
  it("追加と、選んだ個体からの編成の作成（編成に入っていない個体だけ）", () => {
    const onAdd = vi.fn();
    const onCreate = vi.fn();
    const units: UnitView[] = [
      { ...free[0]!, id: 30, code: "EF 9", category: "loco" },
      free[0]!,
      { ...free[0]!, id: 23, code: "コキ 4", consist_id: 1 },
    ];
    render(
      <UnitsPanel
        units={units}
        types={types}
        consists={[consist]}
        busy={false}
        onAdd={onAdd}
        onRename={() => undefined}
        onDelete={() => undefined}
        onCreateConsist={onCreate}
      />,
    );
    fireEvent.change(screen.getByLabelText("追加する形式"), { target: { value: "2" } });
    fireEvent.change(screen.getByLabelText("番号の頭"), { target: { value: "コキ " } });
    fireEvent.change(screen.getByLabelText("最初の番号"), { target: { value: "101" } });
    fireEvent.change(screen.getByLabelText("個数"), { target: { value: "5" } });
    fireEvent.click(screen.getByRole("button", { name: "個体を追加" }));
    expect(onAdd).toHaveBeenCalledWith({ type_id: 2, prefix: "コキ ", start: 101, count: 5 });
    for (const c of ["EF 9", "コキ 3", "コキ 4"])
      fireEvent.click(screen.getByLabelText(`${c} を選ぶ`));
    fireEvent.change(screen.getByLabelText("新しい編成の名前"), { target: { value: "新" } });
    fireEvent.click(screen.getByRole("button", { name: "選んだ個体で編成を作る" }));
    expect(onCreate).toHaveBeenCalledWith("新", [30, 22]);
  });
});

describe("形式（T-301）", () => {
  it("入力の誤りは項目に印を付け、保存した形式を選ぶ", async () => {
    const onSave = vi
      .fn()
      .mockRejectedValueOnce({
        code: "E-VEH-301",
        message_ja: "最高速度は 5〜400 km/h で指定してください",
        entity_ids: ["max_speed_kmh"],
      })
      .mockResolvedValueOnce(2);
    render(
      <TypeEditor
        types={types}
        busy={false}
        onSave={onSave}
        onDelete={() => undefined}
        onSamples={() => undefined}
      />,
    );
    fireEvent.change(screen.getByLabelText("最高速度"), { target: { value: "0" } });
    fireEvent.click(screen.getByRole("button", { name: "形式を保存" }));
    await waitFor(() =>
      expect(screen.getByLabelText("最高速度").getAttribute("aria-invalid")).toBe("true"),
    );
    expect(screen.getByText(/5〜400/)).toBeTruthy();
    expect(onSave.mock.calls[0]![0]).toBe(2);
    expect(onSave.mock.calls[0]![1].max_speed_kmh).toBe(0);
    // 曲線の書式の誤りは送らない
    fireEvent.change(screen.getByLabelText("減速性能の曲線"), { target: { value: "0,1,2" } });
    fireEvent.click(screen.getByRole("button", { name: "形式を保存" }));
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/減速性能は/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("減速性能の曲線"), { target: { value: "0,2.5" } });
    fireEvent.change(screen.getByLabelText("最高速度"), { target: { value: "95" } });
    fireEvent.click(screen.getByRole("button", { name: "形式を保存" }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(2));
    expect(onSave.mock.calls[1]![1].brake_curve).toEqual([[0, 2.5]]);
    // 個体のある形式は消せない
    expect((screen.getByRole("button", { name: "形式を消す" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("形式がないときは見本の案内", () => {
    const onSamples = vi.fn();
    render(
      <TypeEditor
        types={[]}
        busy={false}
        onSave={vi.fn()}
        onDelete={() => undefined}
        onSamples={onSamples}
      />,
    );
    expect(screen.getByText(/見本を追加」で/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "見本を追加" }));
    expect(onSamples).toHaveBeenCalled();
  });
});

describe("走行計算（T-304）", () => {
  const lines = [
    {
      id: 5,
      name: "東西線",
      color: null,
      length_m: 6000,
      start_km_m: 0,
      km_from: "0k000",
      km_to: "6k000",
      segments: 1,
      breaks: [],
    },
  ];
  const result: RunView = {
    result: {
      sections: [
        { from_m: 0, to_m: 2000, run_ms: 100_000, arrive_ms: 100_000, depart_ms: 0, max_kmh: 80 },
        {
          from_m: 2000,
          to_m: 6000,
          run_ms: 200_000,
          arrive_ms: 360_000,
          depart_ms: 160_000,
          max_kmh: 95,
        },
      ],
      profile: [
        { s_m: 0, v_kmh: 0, t_s: 0, vmax_kmh: 95, grade_permil: 0, phase: "Power" },
        { s_m: 3000, v_kmh: 95, t_s: 150, vmax_kmh: 95, grade_permil: 10, phase: "Brake" },
        { s_m: 6000, v_kmh: 0, t_s: 360, vmax_kmh: 95, grade_permil: 0, phase: "Brake" },
      ],
      total_ms: 360_000,
      length_m: 6000,
      max_grade_permil: 10,
      train_length_m: 58.8,
    },
    summary: consist.summary!,
    warnings: ["被牽引重量 1500 t が牽引定数 650 t（最急勾配 25.0‰）を超えています"],
    consist_name: "試験列車",
    line_name: "東西線",
  };

  it("編成・路線・停車を送り、結果を表示する", () => {
    const onRun = vi.fn();
    render(
      <RunPanel
        consists={[consist, { ...consist, id: 9, name: "貨車だけ", summary: null }]}
        lines={lines}
        busy={false}
        result={result}
        error={null}
        onRun={onRun}
      />,
    );
    // 走れない編成（動力車なし）は選べない
    expect(screen.getByLabelText("走らせる編成").textContent).not.toContain("貨車だけ");
    fireEvent.change(screen.getByLabelText("停車"), { target: { value: "2000:60" } });
    fireEvent.click(screen.getByLabelText("終点から起点へ"));
    fireEvent.click(screen.getByRole("button", { name: "計算する" }));
    expect(onRun).toHaveBeenCalledWith({
      consist_id: 1,
      line_id: 5,
      reverse: true,
      stops: [{ at_m: 2000, dwell_s: 60 }],
      via: [],
      propelling: false,
    });
    expect(screen.getByTestId("run-total").textContent).toBe("6分0秒");
    expect(screen.getByLabelText("駅間の時分").textContent).toContain("3分20秒");
    expect(screen.getByText(/牽引定数 650 t/)).toBeTruthy();
    // 停車の書式の誤り
    fireEvent.change(screen.getByLabelText("停車"), { target: { value: "x" } });
    expect((screen.getByRole("button", { name: "計算する" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("推進運転と、車両が入れない線路を出す（FT-009）", () => {
    const onRun = vi.fn();
    render(
      <RunPanel
        consists={[consist]}
        lines={lines}
        busy={false}
        result={{
          ...result,
          propelling: true,
          restrictions: [{ segment: 3, message: "線路 3：高さが建築限界を超えます" }],
        }}
        error={null}
        onRun={onRun}
      />,
    );
    fireEvent.click(screen.getByLabelText("推進運転"));
    fireEvent.click(screen.getByRole("button", { name: "計算する" }));
    expect(onRun.mock.calls[0]![0].propelling).toBe(true);
    expect(screen.getByText(/推進運転：15 km\/h 以下/)).toBeTruthy();
    expect(screen.getByTestId("run-restrictions").textContent).toContain("1 本");
  });

  it("路線がないときの案内と運転曲線", () => {
    render(
      <RunPanel
        consists={[consist]}
        lines={[]}
        busy={false}
        result={null}
        error={null}
        onRun={() => undefined}
      />,
    );
    expect(screen.getByText(/確定した路線がありません/)).toBeTruthy();
    const { container } = render(<RunChart run={result} />);
    expect(container.querySelectorAll("line[stroke='#b03030']").length).toBe(1);
    expect(container.querySelector("polyline")).toBeTruthy();
  });
});

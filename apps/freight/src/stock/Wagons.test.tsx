// trace: FT-301
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { WagonSpec, WagonsView } from "../ipc";
import { WagonsPanel } from "./WagonsPanel";

afterEach(cleanup);

const hopper: WagonSpec = {
  category: "hopper",
  products: [],
  volume_m3: null,
  deck_m: null,
  container_kinds: [],
  hazmat_ok: false,
  kickable: true,
  conv_empty: 1.4,
  conv_loaded: 4,
};

const view: WagonsView = {
  categories: [
    { code: "hopper", symbol: "ホキ", label: "ホッパ車" },
    { code: "tank", symbol: "タキ", label: "タンク車" },
    { code: "container", symbol: "コキ", label: "コンテナ車" },
  ],
  types: [
    {
      id: 5,
      name: "ホキA形 ホッパ車",
      spec: hopper,
      suggested: null,
      symbol: "ホキ",
      units: 2,
      length_m: 12,
      empty_mass_t: 16,
      max_payload_t: 35,
      max_speed_kmh: 95,
      carries: [
        ["limestone", "石灰石"],
        ["coal", "石炭"],
      ],
    },
    {
      id: 6,
      name: "タキA形 タンク車",
      spec: null,
      suggested: { ...hopper, category: "tank", hazmat_ok: true },
      symbol: null,
      units: 0,
      length_m: 13.2,
      empty_mass_t: 17,
      max_payload_t: 45,
      max_speed_kmh: 95,
      carries: [],
    },
  ],
  wagons: [
    {
      id: 11,
      code: "ホキA 1",
      type_id: 5,
      type_name: "ホキA形 ホッパ車",
      symbol: "ホキ",
      status: { kind: "loaded" },
      status_label: "積車",
      location: { kind: "in_consist", consist: 1, position: 1 },
      location_label: "編成「石灰石列車」の 2 両目",
      load: { product: "limestone", tonnes: 30 },
      product_name: "石灰石",
      home: null,
      odometer_km: 120,
      conversion: 4,
    },
    {
      id: 12,
      code: "ホキA 2",
      type_id: 5,
      type_name: "ホキA形 ホッパ車",
      symbol: "ホキ",
      status: { kind: "empty" },
      status_label: "空車",
      location: { kind: "unplaced" },
      location_label: "未配置",
      load: null,
      product_name: null,
      home: null,
      odometer_km: 0,
      conversion: 1.4,
    },
  ],
  products: [
    ["limestone", "石灰石"],
    ["coal", "石炭"],
    ["crude_oil", "原油"],
  ],
};

describe("貨車（FT-301）", () => {
  it("形式の区分・運べる品目と、個体の状態・場所・積荷を表示する", () => {
    render(<WagonsPanel view={view} busy={false} onSaveSpec={vi.fn()} onAct={vi.fn()} />);
    const types = screen.getByRole("table", { name: "貨車形式の一覧" });
    expect(within(types).getByText("石灰石・石炭")).toBeTruthy();
    expect(within(types).getByText("未設定")).toBeTruthy();
    const list = screen.getByRole("table", { name: "貨車個体の一覧" });
    expect(within(list).getByText("編成「石灰石列車」の 2 両目")).toBeTruthy();
    expect(within(list).getByText("石灰石 30 t")).toBeTruthy();
    // 状態で絞る
    fireEvent.change(screen.getByLabelText("状態で絞る"), { target: { value: "empty" } });
    expect(screen.queryByText("ホキA 1")).toBeNull();
    expect(screen.getByText("ホキA 2")).toBeTruthy();
  });

  it("未設定の形式は推定した既定値で設定でき、専用品目を選べる", () => {
    const onSaveSpec = vi.fn();
    render(<WagonsPanel view={view} busy={false} onSaveSpec={onSaveSpec} onAct={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "タキA形 タンク車" }));
    expect((screen.getByLabelText("区分") as HTMLSelectElement).value).toBe("tank");
    fireEvent.click(screen.getByLabelText("専用品目 原油"));
    fireEvent.change(screen.getByLabelText("換算両数（積車）"), { target: { value: "4.4" } });
    fireEvent.click(screen.getByRole("button", { name: "貨車の設定を保存" }));
    expect(onSaveSpec).toHaveBeenCalledTimes(1);
    const [id, spec] = onSaveSpec.mock.calls[0]! as [number, WagonSpec];
    expect(id).toBe(6);
    expect(spec.category).toBe("tank");
    expect(spec.hazmat_ok).toBe(true);
    expect(spec.products).toEqual(["crude_oil"]);
    expect(spec.conv_loaded).toBe(4.4);
    // 設定済みの形式は解除できる
    fireEvent.click(screen.getByRole("button", { name: "ホキA形 ホッパ車" }));
    fireEvent.click(screen.getByRole("button", { name: "設定を外す" }));
    expect(onSaveSpec.mock.calls[1]).toEqual([5, null]);
  });

  it("選んだ貨車に積込・取卸・検修を指示する", () => {
    const onAct = vi.fn();
    render(<WagonsPanel view={view} busy={false} onSaveSpec={vi.fn()} onAct={onAct} />);
    const load = screen.getByRole("button", { name: "積込" }) as HTMLButtonElement;
    expect(load.disabled).toBe(true);
    fireEvent.click(screen.getByLabelText("ホキA 2 を選ぶ"));
    fireEvent.change(screen.getByLabelText("積む品目"), { target: { value: "coal" } });
    fireEvent.change(screen.getByLabelText("積む量 t"), { target: { value: "20" } });
    expect(load.disabled).toBe(false);
    fireEvent.click(load);
    expect(onAct).toHaveBeenLastCalledWith([12], {
      kind: "start_loading",
      product: "coal",
      tonnes: 20,
    });
    fireEvent.click(screen.getByLabelText("ホキA 1 を選ぶ"));
    fireEvent.click(screen.getByRole("button", { name: "取卸" }));
    expect(onAct).toHaveBeenLastCalledWith([11, 12], { kind: "start_unloading" });
    fireEvent.click(screen.getByRole("button", { name: "検修に入れる" }));
    expect(onAct).toHaveBeenLastCalledWith([11, 12], { kind: "maintenance", on: true });
  });

  it("絞り込みで非表示の貨車には操作が当たらず、非数入力でも有限の無効値を送る", () => {
    const onSaveSpec = vi.fn();
    const onAct = vi.fn();
    render(<WagonsPanel view={view} busy={false} onSaveSpec={onSaveSpec} onAct={onAct} />);
    // ホキA 1（積車）と ホキA 2（空車）を選んだあと「空車」で絞ると、表示中の ホキA 2 だけが対象
    fireEvent.click(screen.getByLabelText("ホキA 1 を選ぶ"));
    fireEvent.click(screen.getByLabelText("ホキA 2 を選ぶ"));
    fireEvent.change(screen.getByLabelText("状態で絞る"), { target: { value: "empty" } });
    fireEvent.click(screen.getByRole("button", { name: "検修に入れる" }));
    expect(onAct).toHaveBeenLastCalledWith([12], { kind: "maintenance", on: true });
    // 数値欄に非数を入れても NaN や容積 null に化けず有限の無効値を送る
    fireEvent.click(screen.getByRole("button", { name: "ホキA形 ホッパ車" }));
    fireEvent.change(screen.getByLabelText("容積"), { target: { value: "abc" } });
    fireEvent.change(screen.getByLabelText("換算両数（空車）"), { target: { value: "xyz" } });
    fireEvent.click(screen.getByRole("button", { name: "貨車の設定を保存" }));
    const [, spec] = onSaveSpec.mock.calls[0]! as [number, WagonSpec];
    expect(spec.volume_m3).toBe(-1);
    expect(spec.conv_empty).toBe(-1);
    // コンテナ車に切り替えるとデッキ長の既定値 20 が入る
    fireEvent.change(screen.getByLabelText("区分"), { target: { value: "container" } });
    expect((screen.getByLabelText("デッキ長") as HTMLInputElement).value).toBe("20");
  });
});

it("コンテナ車のデッキの高さと 40ft 対応を設定する（FT-307）", () => {
  const onSaveSpec = vi.fn();
  render(<WagonsPanel view={view} busy={false} onSaveSpec={onSaveSpec} onAct={vi.fn()} />);
  fireEvent.click(screen.getByRole("button", { name: view.types[0]!.name }));
  expect(screen.queryByLabelText("デッキの高さ")).toBeNull();
  fireEvent.change(screen.getByLabelText("区分"), { target: { value: "container" } });
  fireEvent.change(screen.getByLabelText("デッキの高さ"), { target: { value: "0.74" } });
  fireEvent.click(screen.getByLabelText("40ft コンテナに対応"));
  fireEvent.click(screen.getByRole("button", { name: "貨車の設定を保存" }));
  expect(onSaveSpec.mock.calls[0]![1]).toMatchObject({
    category: "container",
    deck_m: 20,
    deck_height_m: 0.74,
    ft40_ok: true,
  });
});

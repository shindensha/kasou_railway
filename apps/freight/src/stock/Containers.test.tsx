// trace: FT-302, FT-307
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ContainerSpec, ContainersView } from "../ipc";
import { ContainersPanel } from "./ContainersPanel";

afterEach(cleanup);

const dry: ContainerSpec = {
  size: "ft12",
  kind: "dry",
  tare_t: 1.6,
  max_load_t: 5,
  volume_m3: 18.7,
  products: [],
  owner: "railway",
  hazmat_ok: false,
  high_cube: false,
};

const view: ContainersView = {
  types: [
    {
      id: 1,
      name: "CA形 12ft 有蓋",
      spec: dry,
      size_label: "12ft",
      kind_label: "有蓋",
      length_m: 3.715,
      count: 2,
      carries: [["paper", "紙"]],
    },
  ],
  containers: [
    {
      id: 1,
      number: "CA-0001",
      type_id: 1,
      type_name: "CA形 12ft 有蓋",
      size_label: "12ft",
      kind_label: "有蓋",
      status: "loaded",
      status_label: "積載",
      location: { kind: "on_wagon", wagon: 2, slot: 0, start_m: 8.1 },
      location_label: "コキA 1 の 1 個目",
      load: { product: "paper", tonnes: 4 },
      product_name: "紙",
      gross_t: 5.6,
    },
    {
      id: 2,
      number: "CA-0002",
      type_id: 1,
      type_name: "CA形 12ft 有蓋",
      size_label: "12ft",
      kind_label: "有蓋",
      status: "empty",
      status_label: "空",
      location: { kind: "unplaced" },
      location_label: "未配置",
      load: null,
      product_name: null,
      gross_t: 1.6,
    },
  ],
  decks: [
    {
      wagon: 2,
      code: "コキA 1",
      deck_m: 20,
      max_payload_t: 40.7,
      used_m: 3.715,
      gross_t: 5.6,
      offset_m: 0,
      items: [[1, "CA-0001", 8.1425, 3.715]],
      consist_label: "見本：コンテナ列車 2 両目",
    },
    {
      wagon: 3,
      code: "コキA 2",
      deck_m: 20,
      max_payload_t: 40.7,
      used_m: 0,
      gross_t: 0,
      offset_m: 0,
      items: [],
      consist_label: null,
    },
  ],
  sizes: [
    ["ft12", "12ft", 3.715],
    ["ft20", "20ft", 6.058],
  ],
  kinds: [
    ["dry", "有蓋"],
    ["tank", "タンク"],
  ],
  products: [["paper", "紙"]],
};

describe("コンテナ（FT-302）", () => {
  it("形式・個体・コンテナ車の積付けを表示する", () => {
    render(<ContainersPanel view={view} busy={false} onEdit={vi.fn()} />);
    const list = screen.getByRole("table", { name: "コンテナの一覧" });
    expect(within(list).getByText("コキA 1 の 1 個目")).toBeTruthy();
    expect(within(list).getByText("紙 4 t")).toBeTruthy();
    const decks = screen.getByRole("table", { name: "コンテナ車の積付け" });
    expect(within(decks).getByText("3.7 / 20 m")).toBeTruthy();
    expect(within(decks).getByText("見本：コンテナ列車 2 両目")).toBeTruthy();
    // デッキの図にコンテナが1個
    expect(screen.getByLabelText("コキA 1 のデッキ").children).toHaveLength(1);
    fireEvent.change(screen.getByLabelText("コンテナを絞る"), { target: { value: "off" } });
    expect(screen.queryByText("CA-0001")).toBeNull();
  });

  it("選んだコンテナに積込・積付け・取りおろしを指示する", () => {
    const onEdit = vi.fn();
    render(<ContainersPanel view={view} busy={false} onEdit={onEdit} />);
    fireEvent.click(screen.getByLabelText("CA-0002 を選ぶ"));
    fireEvent.change(screen.getByLabelText("コンテナに積む品目"), { target: { value: "paper" } });
    fireEvent.change(screen.getByLabelText("コンテナに積む量 t"), { target: { value: "3" } });
    fireEvent.click(screen.getByRole("button", { name: "コンテナに積込" }));
    expect(onEdit.mock.calls[0]![0]).toEqual({
      op: "act",
      ids: [2],
      action: { kind: "load", product: "paper", tonnes: 3 },
    });
    fireEvent.change(screen.getByLabelText("積付ける貨車"), { target: { value: "3" } });
    fireEvent.click(screen.getByRole("button", { name: "貨車に積付け" }));
    expect(onEdit.mock.calls[1]![0]).toEqual({
      op: "act",
      ids: [2],
      action: { kind: "stow", wagon: 3 },
    });
    fireEvent.click(screen.getByRole("button", { name: "貨車から降ろす" }));
    expect(onEdit.mock.calls[2]![0]).toEqual({ op: "act", ids: [2], action: { kind: "unstow" } });
  });

  it("個体を続き番号で足し、形式を作る", () => {
    const onEdit = vi.fn();
    render(<ContainersPanel view={view} busy={false} onEdit={onEdit} />);
    fireEvent.change(screen.getByLabelText("足す個数"), { target: { value: "3" } });
    fireEvent.click(screen.getByRole("button", { name: "個体を足す" }));
    expect(onEdit.mock.calls[0]![0]).toEqual({
      op: "add",
      type_id: 1,
      prefix: "CA-",
      start: 3,
      count: 3,
    });
    fireEvent.click(screen.getByRole("button", { name: "新しい形式" }));
    fireEvent.change(screen.getByLabelText("コンテナ形式の名前"), {
      target: { value: "UTB形 20ft タンク" },
    });
    fireEvent.change(screen.getByLabelText("大きさ"), { target: { value: "ft20" } });
    fireEvent.change(screen.getByLabelText("種類"), { target: { value: "tank" } });
    fireEvent.click(screen.getByLabelText(/危険物を積める/));
    fireEvent.click(screen.getByRole("button", { name: "形式を作る" }));
    const e = onEdit.mock.calls[1]![0];
    expect(e).toMatchObject({ op: "save_type", id: null, name: "UTB形 20ft タンク" });
    expect(e.spec).toMatchObject({ size: "ft20", kind: "tank", hazmat_ok: true });
  });

  it("海上コンテナの形式を作り、コンテナ車の設備と通れる線路を出す（FT-307）", () => {
    const onEdit = vi.fn();
    const decks = view.decks.map((d, i) =>
      i === 0
        ? {
            ...d,
            ft40_ok: true,
            low_floor: true,
            loaded_height_m: 3.936,
            clearance: "標準以上だけ",
          }
        : d,
    );
    const sizes: ContainersView["sizes"] = [...view.sizes, ["ft40", "40ft", 12.192]];
    render(<ContainersPanel view={{ ...view, decks, sizes }} busy={false} onEdit={onEdit} />);
    const table = screen.getByRole("table", { name: "コンテナ車の積付け" });
    expect(table.textContent).toContain("コキA 1 40ft 対応・低床");
    expect(table.textContent).toContain("3.94 m（標準以上だけ）");
    expect(screen.getByLabelText("積付ける貨車").textContent).toContain(
      "3.7/20 m、40ft 対応・低床",
    );
    fireEvent.click(screen.getByRole("button", { name: "新しい形式" }));
    fireEvent.change(screen.getByLabelText("コンテナ形式の名前"), { target: { value: "MD形" } });
    // 12ft では海上コンテナにできない
    expect(screen.queryByLabelText(/海上コンテナ/)).toBeNull();
    fireEvent.change(screen.getByLabelText("大きさ"), { target: { value: "ft40" } });
    expect(screen.queryByLabelText(/背高/)).toBeNull();
    fireEvent.click(screen.getByLabelText(/海上コンテナ/));
    fireEvent.click(screen.getByLabelText(/背高/));
    fireEvent.click(screen.getByRole("button", { name: "形式を作る" }));
    expect(onEdit.mock.calls[0]![0].spec).toMatchObject({
      size: "ft40",
      marine: true,
      high_cube: true,
    });
    // 大きさを 20ft に変えると背高は外れる
    fireEvent.change(screen.getByLabelText("大きさ"), { target: { value: "ft20" } });
    fireEvent.click(screen.getByRole("button", { name: "形式を作る" }));
    expect(onEdit.mock.calls[1]![0].spec).toMatchObject({ marine: true, high_cube: false });
  });

  it("絞り込みで隠れた選択を除外し、選んだ順・不正数値・欠番後の続き番号を守る", () => {
    const onEdit = vi.fn();
    render(<ContainersPanel view={view} busy={false} onEdit={onEdit} />);
    // CA-0002 → CA-0001 の順に選ぶと、その順で積付けに渡される
    fireEvent.click(screen.getByLabelText("CA-0002 を選ぶ"));
    fireEvent.click(screen.getByLabelText("CA-0001 を選ぶ"));
    fireEvent.click(screen.getByRole("button", { name: "貨車に積付け" }));
    expect(onEdit.mock.calls[0]![0]).toMatchObject({ op: "act", ids: [2, 1] });
    // 「貨車の外」に絞ると CA-0001 は非表示になり、操作対象から外れる
    fireEvent.change(screen.getByLabelText("コンテナを絞る"), { target: { value: "off" } });
    fireEvent.click(screen.getByRole("button", { name: "貨車に積付け" }));
    expect(onEdit.mock.calls[1]![0]).toMatchObject({ op: "act", ids: [2] });
    // 足す個数に小数や 500 超を入れると追加ボタンが無効
    const addBtn = screen.getByRole("button", { name: "個体を足す" }) as HTMLButtonElement;
    for (const bad of ["1.5", "0", "501", "abc"]) {
      fireEvent.change(screen.getByLabelText("足す個数"), { target: { value: bad } });
      expect(addBtn.disabled).toBe(true);
    }
    // 形式の数値欄に非数を入れても NaN ではなく -1 を送る
    fireEvent.click(screen.getByRole("button", { name: "新しい形式" }));
    fireEvent.change(screen.getByLabelText("コンテナ形式の名前"), { target: { value: "X" } });
    fireEvent.change(screen.getByLabelText("自重"), { target: { value: "abc" } });
    fireEvent.click(screen.getByRole("button", { name: "形式を作る" }));
    expect(onEdit.mock.calls[2]![0].spec.tare_t).toBe(-1);
    cleanup();
    // 途中欠番（CA-0001 なし、CA-0002 のみ）のときは最大番号 + 1 = 3 から足す
    const gapped = { ...view, containers: [view.containers[1]!] };
    const onEdit2 = vi.fn();
    render(<ContainersPanel view={gapped} busy={false} onEdit={onEdit2} />);
    fireEvent.change(screen.getByLabelText("足す個数"), { target: { value: "2" } });
    fireEvent.click(screen.getByRole("button", { name: "個体を足す" }));
    expect(onEdit2.mock.calls[0]![0]).toMatchObject({ op: "add", start: 3, count: 2 });
  });
});

// trace: T-007, T-010
import { describe, expect, it } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { call, frameStats, formatApiError, isApiError, toApiError, useToasts, AppShell } from "./index";

describe("ipc", () => {
  it("ApiError はそのまま通す", async () => {
    const err = { code: "E-DAT-004", message_ja: "新しい版のファイルです", detail: null, entity_ids: [] };
    const inv = (() => Promise.reject(err)) as never;
    await expect(call(inv, "project_open")).rejects.toEqual(err);
    expect(formatApiError(err)).toBe("新しい版のファイルです（E-DAT-004）");
  });
  it("文字列や Error も ApiError にそろえる", () => {
    expect(isApiError(toApiError("boom"))).toBe(true);
    expect(toApiError(new Error("x")).detail).toBe("x");
    expect(toApiError({ code: "E-X-1", message_ja: "m" }).entity_ids).toEqual([]);
  });
});

describe("frameStats", () => {
  it("25ms 超（1フレーム以上の遅れ）の割合を数える", () => {
    const xs = [...Array(95).fill(16), ...Array(5).fill(33)];
    const s = frameStats(xs);
    expect(s.frames).toBe(100);
    expect(s.longFrames).toBe(5);
    expect(s.longRatio).toBeCloseTo(0.05);
    expect(s.maxMs).toBe(33);
    expect(frameStats([]).frames).toBe(0);
    // 境界：ゆらぎ（17〜20ms）や 25ms ちょうどは遅れに数えない
    const b = frameStats([16.6, 16.8, 20, 25, 25.1]);
    expect(b.longFrames).toBe(1);
  });
});

describe("toast", () => {
  it("最大5件で、エラーは自動で消えない", () => {
    const st = useToasts.getState();
    for (let i = 0; i < 7; i++) st.push("info", `t${i}`);
    expect(useToasts.getState().toasts.map((t) => t.text)).toEqual(["t2", "t3", "t4", "t5", "t6"]);
    const id = st.push("error", "失敗");
    expect(useToasts.getState().toasts.find((t) => t.id === id)?.ttl).toBe(0);
  });
});

describe("AppShell", () => {
  it("モードを並べ、選択を通知する", () => {
    let picked = "";
    render(
      <AppShell
        title="試験"
        modes={[
          { id: "a", label: "産業マップ", glyph: "工" },
          { id: "b", label: "線路", glyph: "線", milestone: "M2" },
        ]}
        current="a"
        onSelect={(id) => (picked = id)}
        attribution="出典：国土地理院"
      >
        <p>中央</p>
      </AppShell>,
    );
    expect(screen.getByText("出典：国土地理院")).toBeTruthy();
    expect(screen.getByRole("button", { name: /産業マップ/ }).getAttribute("aria-current")).toBe("page");
    fireEvent.click(screen.getByRole("button", { name: /線路/ }));
    expect(picked).toBe("b");
  });
});

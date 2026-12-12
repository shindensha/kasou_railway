// trace: T-002, T-009, T-010, FT-008
import { describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";

vi.mock("maplibre-gl", () => {
  class Fake {
    constructor() {
      throw new Error("WebGL は使えません（テスト環境）");
    }
  }
  return {
    Map: Fake,
    Marker: Fake,
    AttributionControl: Fake,
    NavigationControl: Fake,
    ScaleControl: Fake,
    setWorkerUrl: () => undefined,
  };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(() => Promise.resolve(null)),
  Channel: class {
    onmessage: ((m: unknown) => void) | null = null;
  },
}));

import { Workspace } from "./pages/Workspace";
import { buildStyle } from "./map/MapView";
import { LAYERS, gsiBase, isWindowsUA } from "./map/layers";
import { MODES, ATTRIBUTION } from "./modes";
import { installGlobalGuards, resetGuardsForTest } from "./guards";

const root = resolve(import.meta.dirname, "..");

describe("ワークスペースの骨格（FT-008）", () => {
  it("8つのモードと出典を常に表示する", () => {
    render(
      <MemoryRouter initialEntries={["/ws/plan"]}>
        <Routes>
          <Route path="/ws/:mode" element={<Workspace />} />
        </Routes>
      </MemoryRouter>,
    );
    for (const m of MODES)
      expect(screen.getByRole("button", { name: new RegExp(m.label) })).toBeTruthy();
    expect(screen.getByText(ATTRIBUTION)).toBeTruthy();
    expect(screen.getByRole("button", { name: /輸送計画/ }).getAttribute("aria-current")).toBe(
      "page",
    );
    expect(screen.getByText(/M6 で作ります/)).toBeTruthy();
  });
});

describe("地図（T-103）", () => {
  it("地図のモードでは地図と出典を出し、描画できなくても出典は消えない", () => {
    render(
      <MemoryRouter initialEntries={["/ws/track"]}>
        <Routes>
          <Route path="/ws/:mode" element={<Workspace />} />
        </Routes>
      </MemoryRouter>,
    );
    expect(screen.getByTestId("map-attribution").textContent).toContain("出典：国土地理院");
    expect(screen.getByRole("alert").textContent).toContain("地図を表示できません");
    expect(screen.getByRole("radio", { name: "淡色地図" }).getAttribute("aria-checked")).toBe(
      "true",
    );
  });

  it("タイルは gsi プロトコル経由で、全レイヤに出典を付ける", () => {
    expect(gsiBase(true)).toBe("http://gsi.localhost/");
    expect(gsiBase(false)).toBe("gsi://localhost/");
    expect(isWindowsUA("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Edg/131")).toBe(true);
    const style = buildStyle("gsi://localhost/", "出典：国土地理院（地理院タイル）");
    for (const l of LAYERS) {
      const src = style.sources[l.id] as {
        tiles: string[];
        attribution: string;
      };
      expect(src.tiles).toEqual([`gsi://localhost/${l.id}/{z}/{x}/{y}`]);
      expect(src.attribution).toContain("出典：国土地理院（地理院タイル）");
    }
    // 写真・陰影起伏図もある。写真には GRUS 画像の出典を添える
    expect(LAYERS.map((l) => l.id)).toEqual(["pale", "std", "photo", "hillshade"]);
    expect((style.sources.photo as { attribution: string }).attribution).toContain(
      "GRUS画像（© Axelspace）",
    );
    expect((style.sources.pale as { attribution: string }).attribution).not.toContain("GRUS");
    // 外部の URL を直接指定しない
    expect(JSON.stringify(style)).not.toMatch(/https?:\/\//);
  });
});

describe("通信制限の設定（T-009）", () => {
  const conf = JSON.parse(readFileSync(resolve(root, "src-tauri/tauri.conf.json"), "utf8"));
  const csp: string = conf.app.security.csp;
  const dir = (name: string) =>
    csp
      .split(";")
      .map((s) => s.trim())
      .find((s) => s.startsWith(`${name} `)) ?? "";

  it("CSP は設計どおりで、外部への接続元を含まない", () => {
    expect(dir("default-src")).toBe("default-src 'self'");
    // gsi: は Windows 以外、http://gsi.localhost は Windows（WebView2）での地図タイルの取得元（Rust 側の処理）
    expect(dir("connect-src")).toBe(
      "connect-src 'self' ipc: http://ipc.localhost gsi: http://gsi.localhost",
    );
    expect(dir("script-src")).toBe("script-src 'self'");
    expect(dir("object-src")).toBe("object-src 'none'");
    expect(dir("frame-src")).toBe("frame-src 'none'");
    expect(csp).not.toMatch(/unsafe-eval/);
    expect(csp).not.toMatch(/https?:\/\/(?!ipc\.localhost|gsi\.localhost)/);
    expect(csp).not.toMatch(/\*/);
  });

  it("WebView に http・fs・shell の権限を与えない", () => {
    const cap = JSON.parse(
      readFileSync(resolve(root, "src-tauri/capabilities/default.json"), "utf8"),
    );
    const perms: string[] = cap.permissions.map((p: string | { identifier: string }) =>
      typeof p === "string" ? p : p.identifier,
    );
    expect(perms.some((p) => /^(http|fs|shell|opener|dialog):/.test(p))).toBe(false);
    const cargo = readFileSync(resolve(root, "src-tauri/Cargo.toml"), "utf8");
    expect(cargo).not.toMatch(/tauri-plugin-(http|fs|shell)/);
    const pkg = readFileSync(resolve(root, "package.json"), "utf8");
    expect(pkg).not.toMatch(/plugin-(http|fs|shell)/);
  });
});

describe("画面側の安全網（T-009・T-010）", () => {
  it("CSP 違反と未処理エラーをログに送る", () => {
    resetGuardsForTest();
    const log = vi.fn(() => Promise.resolve());
    installGlobalGuards(log);
    const ev = new Event("securitypolicyviolation") as Event & {
      violatedDirective: string;
      blockedURI: string;
    };
    Object.assign(ev, {
      violatedDirective: "connect-src",
      blockedURI: "https://example.com",
    });
    window.dispatchEvent(ev);
    expect(log).toHaveBeenCalledWith("warn", "CSP違反: connect-src https://example.com");
  });
});

describe("線形の下書きの一覧（T-105）", () => {
  it("（前のテストの描画を片付ける）", () => cleanup());
  it("線路モードでは右に IP の一覧を出す", () => {
    render(
      <MemoryRouter initialEntries={["/ws/track"]}>
        <Routes>
          <Route path="/ws/:mode" element={<Workspace />} />
        </Routes>
      </MemoryRouter>,
    );
    expect(screen.getByRole("region", { name: "線形の下書き" })).toBeTruthy();
    expect(screen.getByText("IP がありません。")).toBeTruthy();
  });
});

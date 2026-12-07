// trace: T-002, T-009, T-010, FT-008
import { describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(() => Promise.resolve(null)),
  Channel: class {
    onmessage: ((m: unknown) => void) | null = null;
  },
}));

import { Workspace } from "./pages/Workspace";
import { MODES, ATTRIBUTION } from "./modes";
import { installGlobalGuards, resetGuardsForTest } from "./guards";

const root = resolve(import.meta.dirname, "..");

describe("ワークスペースの骨格（FT-008）", () => {
  it("8つのモードと出典を常に表示する", () => {
    render(
      <MemoryRouter initialEntries={["/ws/track"]}>
        <Routes>
          <Route path="/ws/:mode" element={<Workspace />} />
        </Routes>
      </MemoryRouter>,
    );
    for (const m of MODES) expect(screen.getByRole("button", { name: new RegExp(m.label) })).toBeTruthy();
    expect(screen.getByText(ATTRIBUTION)).toBeTruthy();
    expect(screen.getByRole("button", { name: /線路/ }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByText(/M2 で作ります/)).toBeTruthy();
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
    expect(dir("connect-src")).toBe("connect-src 'self' ipc: http://ipc.localhost gsi:");
    expect(dir("script-src")).toBe("script-src 'self'");
    expect(dir("object-src")).toBe("object-src 'none'");
    expect(dir("frame-src")).toBe("frame-src 'none'");
    expect(csp).not.toMatch(/unsafe-eval/);
    expect(csp).not.toMatch(/https?:\/\/(?!ipc\.localhost)/);
    expect(csp).not.toMatch(/\*/);
  });

  it("WebView に http・fs・shell の権限を与えない", () => {
    const cap = JSON.parse(readFileSync(resolve(root, "src-tauri/capabilities/default.json"), "utf8"));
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
    const ev = new Event("securitypolicyviolation") as Event & { violatedDirective: string; blockedURI: string };
    Object.assign(ev, { violatedDirective: "connect-src", blockedURI: "https://example.com" });
    window.dispatchEvent(ev);
    expect(log).toHaveBeenCalledWith("warn", "CSP違反: connect-src https://example.com");
  });
});

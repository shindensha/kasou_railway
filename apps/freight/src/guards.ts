// 画面側の安全網：CSP 違反・未処理の例外をローカルログに残す（T-009、T-010）。
import { api } from "./ipc";

let installed = false;

export function installGlobalGuards(log: typeof api.logFrontend = api.logFrontend) {
  if (installed) return;
  installed = true;
  window.addEventListener("securitypolicyviolation", (e) => {
    void log("warn", `CSP違反: ${e.violatedDirective} ${e.blockedURI}`).catch(() => undefined);
  });
  window.addEventListener("error", (e) => {
    void log("error", `画面のエラー: ${e.message} @ ${e.filename}:${e.lineno}`).catch(() => undefined);
  });
  window.addEventListener("unhandledrejection", (e) => {
    const r = e.reason as unknown;
    void log("error", `未処理の Promise 失敗: ${r instanceof Error ? r.message : JSON.stringify(r)}`).catch(
      () => undefined,
    );
  });
}

/** テスト用 */
export function resetGuardsForTest() {
  installed = false;
}

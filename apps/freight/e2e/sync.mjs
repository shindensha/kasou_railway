// 時刻表と運行図表の双方向同期の E2E（T-407）：列車 300 本のプロジェクト（e2e/fixtures/e2e-sync.krf）で、
// 時刻表で直すと図表のスジが、図表でドラッグすると時刻表のセルが変わることと、編集を送ってから両方を
// 描き終えるまでの時間（画面が性能の計測 `kr-sync` に残す）を確かめる。
// 必要なもの・実行は smoke.mjs と同じ：FREIGHT_APP=<アプリの実行ファイル> node e2e/sync.mjs
// trace: T-407
import { spawn } from "node:child_process";
import { copyFileSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { remote } from "webdriverio";

/** 目標 [ms]（DES-06 §10.3） */
const TARGET_MS = 100;
const exe = process.platform === "win32" ? "sozo-freight.exe" : "sozo-freight";
const app = process.env.FREIGHT_APP ?? resolve(import.meta.dirname, "../../../target/release", exe);
const shots = resolve(import.meta.dirname, "screenshots");
mkdirSync(shots, { recursive: true });
const project = resolve(tmpdir(), `kasou-sync-${process.pid}.krf`);
copyFileSync(resolve(import.meta.dirname, "fixtures", "e2e-sync.krf"), project);
process.env.FREIGHT_E2E_PROJECT = project;

const driverArgs = process.env.MSEDGEDRIVER ? ["--native-driver", process.env.MSEDGEDRIVER] : [];
const driver = spawn("tauri-driver", driverArgs, { stdio: ["ignore", "inherit", "inherit"] });
let browser;
let failed = 0;
const check = (ok, label) => {
  console.log(`${ok ? "合格" : "不合格"}: ${label}`);
  if (!ok) failed++;
};

try {
  await sleep(1500);
  browser = await remote({
    hostname: "127.0.0.1",
    port: 4444,
    logLevel: "warn",
    capabilities: { "tauri:options": { application: app } },
  });
  const click = async (sel) => browser.execute((el) => el.click(), await browser.$(sel));
  await (await browser.$("h1")).waitForExist({ timeout: 20000 });
  await (await browser.$("button=開く…")).click();
  await browser.waitUntil(
    async () => (await (await browser.$("body")).getText()).includes("同期"),
    { timeout: 20000 },
  );
  await browser.execute(() => {
    window.location.hash = "#/ws/diagram";
  });
  const canvas = await browser.$('canvas[aria-label="運行図表"]');
  await canvas.waitForExist({ timeout: 20000 });
  await browser.waitUntil(async () => (await canvas.getAttribute("data-trains")) === "300", {
    timeout: 20000,
  });
  await click('button[role="tab"]*=時刻表');

  // 時刻表で選ぶと、図表がその列車の見える所へ動く（最初は 1 日全体。拡大してから遠い列車を選ぶ）
  const cell = (n, row) => `[data-testid="tt-${n}-${row}"]`;
  const grab = async () => (await canvas.getAttribute("data-grab-move")) ?? "";
  const text = async (sel) => (await (await browser.$(sel)).getText()).trim();
  await (await browser.$(cell(1, 3))).waitForExist({ timeout: 20000 });
  // 見えている列だけを描くので、離れた列車（151・152 は 76 番目の列）はスクロールして出す
  const scrollGrid = async (n) => {
    await browser.execute(
      (k) => {
        const el = document.querySelector(".kr-ttgrid-scroll");
        el.scrollLeft = ((k - 3) / 150) * el.scrollWidth;
      },
      Math.ceil(n / 2),
    );
    await (await browser.$(cell(n, 3))).waitForExist({ timeout: 5000 });
  };
  await click(cell(1, 3));
  for (let i = 0; i < 14; i++) {
    await browser.execute((el) => {
      const r = el.getBoundingClientRect();
      el.dispatchEvent(
        new WheelEvent("wheel", {
          deltaY: -100,
          clientX: r.left + 90,
          clientY: r.top + 100,
          bubbles: true,
        }),
      );
    }, canvas);
    await sleep(40);
  }
  await scrollGrid(151);
  await (await browser.$(cell(151, 3))).click(); // キーボードで直すので、フォーカスも移す
  await sleep(300);
  const width = (await canvas.getSize()).width;
  const at = Number((await grab()).split(",")[0]);
  check(at > 0 && at < width, `時刻表で選んだ列車が図表の見える所に出る（x = ${at} / ${width}）`);

  const measures = () =>
    browser.execute(() =>
      performance.getEntriesByName("kr-sync").map((e) => ({ ms: e.duration, ...e.detail })),
    );
  const median = (a) => a.slice().sort((x, y) => x - y)[Math.floor(a.length / 2)];
  const waitCount = (n) =>
    browser.waitUntil(async () => (await measures()).length >= n, { timeout: 15000, interval: 20 });
  const report = (label, entries) => {
    const a = entries.map((e) => e.ms);
    const m = median(a);
    const part = (k) => median(entries.map((e) => e[k])).toFixed(0);
    console.log(
      `内訳：結果が届くまで ${part("reply")}・組み立て ${part("draw")}・表示 ${part("paint")} ms`,
    );
    check(
      m <= TARGET_MS,
      `${label}：中央値 ${m.toFixed(0)} ms・最大 ${Math.max(...a).toFixed(0)} ms（目標 ${TARGET_MS} ms、${a.length} 回）`,
    );
  };

  // 時刻表 → 図表：始発の時刻を +1 分ずつ。セルとスジの両方が変わる
  const before = [await text(cell(151, 3)), await grab()];
  let n = (await measures()).length;
  const n0 = n;
  for (let i = 0; i < 10; i++) {
    await browser.keys(["+", "1", "Enter"]);
    n += 1;
    await waitCount(n);
    await sleep(60);
  }
  const after = [await text(cell(151, 3)), await grab()];
  check(
    after[0] !== before[0] && after[1] !== before[1],
    `時刻表で直すと図表のスジも動く（${before[0]} → ${after[0]}、x = ${before[1]} → ${after[1]}）`,
  );
  report("時刻表の編集から図表の更新まで", (await measures()).slice(n0));
  await browser.saveScreenshot(resolve(shots, "20-sync-grid.png"));

  // 図表 → 時刻表：スジを左右にドラッグ
  const n1 = n;
  let changed = 0;
  for (let i = 0; i < 10; i++) {
    const old = await text(cell(151, 3));
    const [gx, gy] = (await grab()).split(",").map(Number);
    const r = await browser.execute((el) => {
      const b = el.getBoundingClientRect();
      return [b.left, b.top];
    }, canvas);
    const [x, y] = [Math.round(r[0] + gx), Math.round(r[1] + gy)];
    const dx = i % 2 === 0 ? 60 : -60;
    await browser.performActions([
      {
        type: "pointer",
        id: "mouse",
        parameters: { pointerType: "mouse" },
        actions: [
          { type: "pointerMove", origin: "viewport", x, y },
          { type: "pointerDown", button: 0 },
          { type: "pointerMove", origin: "viewport", x: x + dx / 2, y, duration: 40 },
          { type: "pointerMove", origin: "viewport", x: x + dx, y, duration: 40 },
          { type: "pointerUp", button: 0 },
        ],
      },
    ]);
    await browser.releaseActions();
    n += 1;
    await waitCount(n);
    if ((await text(cell(151, 3))) !== old) changed++;
  }
  check(changed === 10, `図表でドラッグすると時刻表のセルも変わる（${changed} / 10 回）`);
  report("図表のドラッグから時刻表の更新まで", (await measures()).slice(n1));

  // 元に戻すと両方が戻る
  const last = [await text(cell(151, 3)), await grab()];
  await (await browser.$("button=元に戻す")).click();
  await browser
    .waitUntil(async () => (await text(cell(151, 3))) !== last[0], { timeout: 10000 })
    .catch(() => undefined);
  check(
    (await text(cell(151, 3))) !== last[0] && (await grab()) !== last[1],
    "「元に戻す」で時刻表と図表の両方が戻る",
  );

  // 図表で上りの列車を選ぶと、時刻表も上りに切り替わる
  await click('[aria-label="時刻表の向き"] button:nth-child(2)');
  await scrollGrid(152);
  await click(cell(152, 3));
  await sleep(200);
  const up = (await grab()).split(",").map(Number);
  await click('[aria-label="時刻表の向き"] button:nth-child(1)');
  await scrollGrid(151);
  await click(cell(151, 3));
  await sleep(200);
  await browser.execute(
    (el, x, y) => {
      const r = el.getBoundingClientRect();
      for (const t of ["mousedown", "mouseup"]) {
        el.dispatchEvent(
          new MouseEvent(t, { clientX: r.left + x, clientY: r.top + y, button: 0, bubbles: true }),
        );
      }
    },
    canvas,
    up[0],
    up[1],
  );
  await sleep(300);
  check(
    await (await browser.$(cell(152, 3))).isExisting(),
    "図表で上りの列車を選ぶと時刻表も上りになる",
  );
  await browser.saveScreenshot(resolve(shots, "21-sync-diagram.png"));

  // 全体最適化（T-506）：競合だらけの 300 本を、設定で「全体最適化」にして調整する
  const conflicts = async () => Number(await canvas.getAttribute("data-conflicts"));
  const c0 = await conflicts();
  await browser.execute(() => {
    document.querySelector(".kr-adjust-set").open = true;
  });
  await (await browser.$('select[aria-label="調整の方法"]')).selectByAttribute("value", "global");
  await browser.saveScreenshot(resolve(shots, "22-adjust-settings.png"));
  const t0 = Date.now();
  await click("button=自動調整");
  const result = await browser.$('section[aria-label="変更案"]');
  await result.waitForExist({ timeout: 45000 }).catch(() => undefined);
  const spent = (Date.now() - t0) / 1000;
  const shown = (await result.isExisting()) ? await result.getText() : "";
  const how = /計算 [\d.]+ 秒(（[^）]*）)?/.exec(shown)?.[0] ?? "";
  await browser.saveScreenshot(resolve(shots, "23-global-adjust.png"));
  // 変更案（T-508）：採用するまで競合は残り、採用すると 0 件になる
  const [ghosts, tab] = [
    Number(await canvas.getAttribute("data-ghosts")),
    await (await browser.$('button[role="tab"]*=競合（')).getText(),
  ];
  check(
    ghosts > 50 && tab === `競合（${c0}）`,
    `全体最適化の変更案が図に重なり、ダイヤはまだ変わらない（変わる列車 ${ghosts} 本、${tab}）`,
  );
  await click("button=案1を採用");
  await result.waitForExist({ timeout: 15000, reverse: true }).catch(() => undefined);
  const c1 = await conflicts();
  check(
    c0 > 100 && c1 === 0 && spent < 32,
    `全体最適化の案を採用すると 300 本の競合がなくなる（${c0} 件 → ${c1} 件、${spent.toFixed(1)} 秒。${how}）`,
  );
  // 既定のソルバは CP-SAT（OI-07）。サイドカーを同梱したアプリの試験では、必ず使っていることを確かめる
  const solver = /（([^（）]+?) を \d+ 回使用）/.exec(how)?.[1] ?? "なし";
  if (process.env.E2E_REQUIRE_CPSAT) check(solver === "CP-SAT", `CP-SAT で最適化した（${solver}）`);
  else console.log(`参考：最適化のソルバ ${solver}`);
  await (await browser.$("button=元に戻す")).click();
  const undone = await browser
    .waitUntil(async () => (await conflicts()) === c0, { timeout: 10000 })
    .then(
      () => true,
      () => false,
    );
  check(undone, "「元に戻す」1回で採用の前に戻る");
} catch (e) {
  if (browser) await browser.saveScreenshot(resolve(shots, "29-failed.png")).catch(() => undefined);
  console.error("同期の E2E の実行に失敗:", e);
  failed++;
} finally {
  if (browser) await browser.deleteSession().catch(() => undefined);
  driver.kill();
  rmSync(project, { force: true });
}
console.log(failed === 0 ? "同期の E2E：すべて合格" : `同期の E2E：不合格 ${failed} 件`);
process.exit(failed === 0 ? 0 : 1);

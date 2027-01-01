// 起動スモーク（T-002・T-009・FT-008）：アプリを WebDriver で起動し、トップ画面と診断画面を確かめて画面写真を残す。
// プロジェクトを使う確認（T-303・T-305）は、e2e/fixtures/e2e-run.krf の写しを開く（環境変数 FREIGHT_E2E_PROJECT。
// アプリはこの変数があればファイル選択の画面を出さずにそのパスを使う）。
// trace: T-002, T-009, T-103, FT-008, T-301, T-201, T-303, T-305
//
// 必要なもの：tauri-driver（cargo install tauri-driver）と、
//   Windows：WebView2 と同じ版の Microsoft Edge Driver（msedgedriver）
//   Linux  ：WebKitWebDriver（webkit2gtk-driver）
// 実行：FREIGHT_APP=<アプリの実行ファイル> node e2e/smoke.mjs
import { spawn } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { remote } from "webdriverio";

const exe = process.platform === "win32" ? "sozo-freight.exe" : "sozo-freight";
const app = process.env.FREIGHT_APP ?? resolve(import.meta.dirname, "../../../target/release", exe);
const shots = resolve(import.meta.dirname, "screenshots");
mkdirSync(shots, { recursive: true });

// 試験用プロジェクトの写し（元のファイルは変えない）
const project = resolve(tmpdir(), `kasou-e2e-${process.pid}.krf`);
copyFileSync(resolve(import.meta.dirname, "fixtures", "e2e-run.krf"), project);
process.env.FREIGHT_E2E_PROJECT = project;
// 港のデータは試験用の下絵DB（架空の港、tools/freight-data の sample）を使う（FT-212）
process.env.FREIGHT_UNDERLAY = resolve(
  import.meta.dirname,
  "../../../fixtures/freight/underlay-test.sqlite",
);

// Windows では Edge Driver の場所を明示できる（CI では MSEDGEDRIVER に入れる）
const driverArgs = process.env.MSEDGEDRIVER ? ["--native-driver", process.env.MSEDGEDRIVER] : [];
const driver = spawn("tauri-driver", driverArgs, { stdio: ["ignore", "inherit", "inherit"] });
let browser;
let failed = 0;
/** 失敗したときの画面の状態と、アプリのログの終わりを記録に残す（画面写真を見られなくても原因を追えるように） */
async function printState(b) {
  const st = await b
    .execute(() => ({
      url: window.location.href,
      root: document.getElementById("root")?.innerHTML.length ?? -1,
      dialog: document.querySelector('[role="alertdialog"],[role="dialog"]')?.textContent ?? null,
      text: document.body.innerText.replace(/\s+/g, " ").slice(0, 800),
    }))
    .catch((e) => ({ 取得できません: String(e) }));
  console.error("失敗したときの画面:", JSON.stringify(st));
  const base = process.env.LOCALAPPDATA ?? resolve(process.env.HOME ?? "", ".local/state");
  const dir = resolve(base, "kasou_railway/freight/logs");
  if (!existsSync(dir)) return;
  const last = readdirSync(dir)
    .filter((f) => f.endsWith(".jsonl"))
    .sort()
    .at(-1);
  if (last) {
    const lines = readFileSync(resolve(dir, last), "utf8").trimEnd().split("\n");
    console.error(`アプリのログ（${last} の終わり）:\n${lines.slice(-25).join("\n")}`);
  }
}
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

  const h1 = await browser.$("h1");
  await h1.waitForExist({ timeout: 20000 });
  check((await h1.getText()) === "創造貨物鉄路", "トップ画面の見出し");
  await browser.saveScreenshot(resolve(shots, "01-home.png"));

  // 診断画面 → 通信制限の確認
  await (await browser.$("=診断（動作確認）")).click();
  const btn = await browser.$("button=確認する");
  await btn.waitForExist({ timeout: 10000 });
  await btn.click();
  await browser.waitUntil(async () => (await browser.$$("li")).length >= 4, { timeout: 15000 });
  const items = await browser.$$("li");
  const texts = [];
  for (const li of items) texts.push(await li.getText());
  for (const t of texts) check(t.startsWith("合格"), t);
  await browser.saveScreenshot(resolve(shots, "02-diagnostics-net.png"));

  // 重い計算が画面を止めないこと（T-007）。計算が終わり、その間も画面が応答していることを確かめる。
  // 滑らかさ（遅れたフレームが 5% 未満）は CPU・GPU に強く依存するため、ここでは数値を記録するだけにし、
  // 合否は実機（Windows）の診断画面で判定する。
  await (await browser.$("button=計算を開始")).click();
  await browser.waitUntil(
    async () => (await (await browser.$("body")).getText()).includes("完了（"),
    { timeout: 30000 },
  );
  const dd = await browser.$("dd.ok, dd.ng");
  check(true, `重い計算が完了し、画面は応答を続けた（参考：遅れたフレーム ${await dd.getText()}）`);
  await browser.saveScreenshot(resolve(shots, "03-diagnostics-calc.png"));

  // 意図的な panic → ダイアログ表示（T-010）。ログ・クラッシュ記録ファイルはアプリのデータフォルダに出る。
  await (await browser.$("button=意図的にエラーを起こす")).click();
  const dlg = await browser.$('[role="alertdialog"]');
  await dlg.waitForExist({ timeout: 10000 });
  const txt = await dlg.getText();
  check(
    txt.includes("問題が発生しました") && txt.includes("診断のための意図的なエラーです"),
    "panic でエラーダイアログが出る",
  );
  check(txt.includes("記録ファイル"), "クラッシュ記録ファイルの場所が表示される");
  await browser.saveScreenshot(resolve(shots, "04-fatal-dialog.png"));
  await (await browser.$("button=閉じる")).click();
  check(
    (await (await browser.$("h1")).getText()) === "診断",
    "ダイアログを閉じてもアプリは動き続ける",
  );

  // 地図（T-103）：地図のモードで出典が常に表示される。タイルは通信できる環境でだけ写る
  await browser.execute(() => {
    window.location.hash = "#/ws/track";
  });
  const attr = await browser.$(".maplibregl-ctrl-attrib");
  await attr.waitForExist({ timeout: 10000 });
  const shown = await browser
    .waitUntil(async () => (await attr.getText()).includes("出典：国土地理院"), { timeout: 10000 })
    .then(
      () => true,
      () => false,
    );
  check(shown, "地図に出典が表示される");
  await browser.pause(3000); // タイルの読み込みを待つ
  await browser.saveScreenshot(resolve(shots, "05-map.png"));
  await (await browser.$("button=標準地図")).click();
  await browser.pause(2000);
  check(
    (await attr.getText()).includes("出典：国土地理院"),
    "レイヤを切り替えても出典が表示される",
  );
  await browser.saveScreenshot(resolve(shots, "06-map-std.png"));

  // 線形の下書き（T-105）：地図を3回クリックすると、線形が計算されて一覧に出る
  // 実際の線路の距離（数十 km）になるよう拡大してから置く
  for (let i = 0; i < 6; i++) {
    await (await browser.$(".maplibregl-ctrl-zoom-in")).click();
    await browser.pause(150);
  }
  await browser.pause(800);
  const canvas = await browser.$(".maplibregl-canvas");
  for (const [x, y] of [
    [-300, 60],
    [0, 60],
    [220, -120],
  ]) {
    await canvas.click({ x, y });
    await browser.pause(300);
  }
  const panel = await browser.$('[aria-label="線形の下書き"]');
  const computed = await browser
    .waitUntil(async () => (await panel.getText()).includes("延長"), { timeout: 10000 })
    .then(
      () => true,
      () => false,
    );
  const ptxt = await panel.getText();
  check(
    computed && ptxt.includes("起点") && ptxt.includes("終点") && /°/.test(ptxt),
    "地図のクリックで IP を置くと線形が計算される",
  );
  await browser.saveScreenshot(resolve(shots, "07-align-draft.png"));

  // 縦断（T-106〜T-110）：下ドックに縦断図と、確定できるかどうかが出る。通信できない環境では地表なしで出る
  const status = await browser.$('[data-testid="profile-status"]');
  const profiled = await status.waitForExist({ timeout: 60000 }).then(
    () => true,
    () => false,
  );
  const chart = await browser.$('[data-testid="profile-chart"]');
  check(profiled && (await chart.isExisting()), "縦断図と確定の可否が表示される");
  await browser.saveScreenshot(resolve(shots, "08-profile.png"));

  // 確定（T-111）：プロジェクトを開いていないので確定できず、理由が出る
  const commitBtn = await browser.$("button=確定");
  const ptxt2 = await panel.getText();
  check(
    (await commitBtn.isExisting()) &&
      !(await commitBtn.isEnabled()) &&
      ptxt2.includes("プロジェクトを開くと確定できます"),
    "プロジェクトがなければ確定できず、理由が表示される",
  );
  // 建設費モード（T-114）はプロジェクト設定なので、プロジェクトがなければ切り替えられない
  const costBox = await browser.$('//label[contains(., "建設費")]/input');
  check(
    (await costBox.isExisting()) && !(await costBox.isEnabled()),
    "プロジェクトがなければ建設費モードは切り替えられない",
  );

  // 自動ルート候補（T-113）：この環境は標高を取得できないので、理由が出る（通信できる環境では比較表が出る）
  await (await browser.$("button=ルート候補")).click();
  const candPanel = await browser.$('[aria-label="ルート候補"]');
  const candShown = await browser
    .waitUntil(
      async () =>
        (await candPanel.isExisting()) && /標高を取得できない|延長/.test(await candPanel.getText()),
      { timeout: 120000 },
    )
    .then(
      () => true,
      () => false,
    );
  check(candShown, "ルート候補を押すと、比較表か取得できない理由が出る");
  await browser.saveScreenshot(resolve(shots, "09-candidates.png"));

  // 車両モード（M3）：プロジェクトがなければ案内が出る（形式・個体・編成の操作は vitest で確かめる）
  await browser.execute(() => {
    window.location.hash = "#/ws/stock";
  });
  const body = await browser.$("body");
  const stockShown = await browser
    .waitUntil(
      async () =>
        (await body.getText()).includes("プロジェクトを開くと、車両の形式・個体・編成を作れます"),
      { timeout: 10000 },
    )
    .then(
      () => true,
      () => false,
    );
  check(stockShown, "車両モードはプロジェクトがなければ案内を出す");
  await browser.saveScreenshot(resolve(shots, "10-stock.png"));

  // 貨物駅モード（M3）：地図が出て、プロジェクトがなければ案内が出る（駅・配線図の操作は vitest で確かめる）
  await browser.execute(() => {
    window.location.hash = "#/ws/station";
  });
  const stationShown = await browser
    .waitUntil(
      async () =>
        (await (await browser.$(".maplibregl-ctrl-attrib")).isExisting()) &&
        (await body.getText()).includes("プロジェクトが開かれていません"),
      { timeout: 10000 },
    )
    .then(
      () => true,
      () => false,
    );
  check(stationShown, "貨物駅モードは地図を表示し、プロジェクトがなければ案内を出す");
  await browser.saveScreenshot(resolve(shots, "11-station.png"));

  // ---- 試験用プロジェクトを開く ----
  await browser.execute(() => {
    window.location.hash = "#/";
  });
  await (await browser.$("button=開く…")).click();
  const opened = await browser
    .waitUntil(async () => (await body.getText()).includes("E2E 試験線"), { timeout: 20000 })
    .then(
      () => true,
      () => false,
    );
  check(opened, "試験用プロジェクトを開ける");

  // 性能曲線エディタ（T-303）：機関車の引張力の曲線の点をドラッグし、保存すると保存値が変わる
  await browser.execute(() => {
    window.location.hash = "#/ws/stock";
  });
  // 「形式」のタブで、電気機関車（EF-A）を選ぶ
  const openLoco = async () => {
    const tabBtn = await browser.$("button=形式");
    await tabBtn.waitForExist({ timeout: 15000 });
    await tabBtn.click();
    const typeSel = await browser.$('select[aria-label="形式を選ぶ"]');
    await typeSel.waitForExist({ timeout: 15000 });
    const opts = await typeSel.$$("option");
    let ef = 0;
    for (let i = 0; i < opts.length; i++) if ((await opts[i].getText()).includes("EF-A")) ef = i;
    await typeSel.selectByIndex(ef);
  };
  await openLoco();
  const curve = await browser.$('[data-testid="curve-force"]');
  await curve.waitForExist({ timeout: 15000 });
  const pt = await browser.$('[data-testid="curve-force-pt-1"]');
  await pt.scrollIntoView();
  const before = await pt.getAttribute("aria-label");
  await browser
    .action("pointer", { parameters: { pointerType: "mouse" } })
    .move({ origin: pt })
    .down()
    .move({ origin: pt, x: 0, y: -40, duration: 200 })
    .up()
    .perform();
  const dragged = await (
    await browser.$('[data-testid="curve-force-pt-1"]')
  ).getAttribute("aria-label");
  check(dragged !== before, `点をドラッグすると値が変わる（${before} → ${dragged}）`);
  await (await browser.$("button=形式を保存")).click();
  await sleep(1500);
  // 別のモードへ移って戻る（保存した値を読み直す）
  await browser.execute(() => {
    window.location.hash = "#/ws/track";
  });
  await sleep(1000);
  await browser.execute(() => {
    window.location.hash = "#/ws/stock";
  });
  await openLoco();
  const pt2 = await browser.$('[data-testid="curve-force-pt-1"]');
  await pt2.waitForExist({ timeout: 15000 });
  const saved = await pt2.getAttribute("aria-label");
  check(saved === dragged && saved !== before, `保存した値が読み直しても残る（${saved}）`);
  // 車両限界・軸重（FT-009）：EF-A は 6 軸
  const axles = await browser.$('input[aria-label="1両の軸数"]');
  check(
    (await axles.isExisting()) && (await axles.getValue()) === "6",
    "形式に外形の高さ・幅・軸数がある（EF-A は 6 軸）",
  );
  await browser.saveScreenshot(resolve(shots, "12-curve-editor.png"));

  // 運転曲線（T-305）：編成を選んで走行計算するとグラフが出る。タブで時間-速度に切り替えられる
  const runBtn = await browser.$("button=計算する");
  await runBtn.scrollIntoView();
  await runBtn.click();
  const runChart = await browser.$('[data-testid="run-chart-ds"]');
  const chartShown = await runChart.waitForExist({ timeout: 20000 }).then(
    () => true,
    () => false,
  );
  check(chartShown, "列車を選んで計算すると距離-速度のグラフが出る");
  await (await browser.$('button[role="tab"]=時間-速度')).click();
  check(
    await (await browser.$('[data-testid="run-chart-ts"]')).isExisting(),
    "時間-速度のグラフに切り替えられる",
  );
  await runChart.scrollIntoView().catch(() => undefined);
  await browser.saveScreenshot(resolve(shots, "13-run-chart.png"));

  // 推進運転（FT-009）：全区間 15 km/h 以下なので所要時分が延びる
  const totalOf = async () => {
    const t = String(
      await (await browser.$('[data-testid="run-total"]')).getProperty("textContent"),
    );
    const h = t.match(/(\d+)時間/);
    const m = t.match(/(\d+)分/);
    const sec = t.match(/(\d+)秒/);
    if (!m && !sec) return NaN;
    return (h ? Number(h[1]) * 3600 : 0) + (m ? Number(m[1]) * 60 : 0) + (sec ? Number(sec[1]) : 0);
  };
  const normalS = await totalOf();
  const propel = await browser.$('input[aria-label="推進運転"]');
  await propel.scrollIntoView();
  await propel.click();
  await (await browser.$("button=計算する")).click();
  const pushed = await browser
    .waitUntil(async () => await browser.$("span*=推進運転：15 km/h 以下").isExisting(), {
      timeout: 20000,
    })
    .then(
      () => true,
      () => false,
    );
  const pushS = await totalOf();
  check(pushed && pushS > normalS, `推進運転は所要時分が延びる（${normalS} s → ${pushS} s）`);

  // 貨車（FT-301）：見本の貨車形式は区分が設定され、編成に入った貨車個体の状態を変えられる
  const wagonTab = await browser.$('button[role="tab"]=貨車');
  await wagonTab.scrollIntoView();
  await wagonTab.click();
  const wagonTypes = await browser.$('table[aria-label="貨車形式の一覧"]');
  const wagonTypesShown = await wagonTypes.waitForExist({ timeout: 15000 }).then(
    () => true,
    () => false,
  );
  const wagonTypesText = wagonTypesShown ? await wagonTypes.getText() : "";
  check(
    ["コキ", "タキ", "ホキ", "チキ", "ワム", "トキ", "シキ"].every((x) =>
      wagonTypesText.includes(x),
    ),
    "見本の貨車形式に区分（コキ・タキ・ホキ・チキ・ワム・トキ・シキ）が設定されている",
  );
  const wagonList = await browser.$('table[aria-label="貨車個体の一覧"]');
  check((await wagonList.getText()).includes("両目"), "貨車個体が編成の中の位置で追跡される");
  const pick = await browser.$('input[aria-label="コキA 1 を選ぶ"]');
  await browser.execute((el) => el.click(), pick);
  await browser.execute((el) => el.click(), await browser.$("button=検修に入れる"));
  const inMaint = await browser
    .waitUntil(
      async () =>
        (await (await browser.$('table[aria-label="貨車個体の一覧"]')).getText()).includes("検修"),
      {
        timeout: 10000,
      },
    )
    .then(
      () => true,
      () => false,
    );
  check(inMaint, "選んだ貨車を検修に入れると状態が「検修」になる");
  await browser.saveScreenshot(resolve(shots, "13b-wagons.png"));
  await browser.execute((el) => el.click(), await browser.$("button=検修から出す"));
  await sleep(800);

  // 編成エディタ（FT-303）：2・3 両目を入れ替えて保存すると、読み直しても並びが残る。連結の検査結果が出る
  await browser.execute((el) => el.click(), await browser.$('button[role="tab"]=編成'));
  const car = (i) => browser.$(`[data-testid="car-${i}"] strong`);
  const strip = await browser.$('[data-testid="car-2"]');
  const stripShown = await strip.waitForExist({ timeout: 15000 }).then(
    () => true,
    () => false,
  );
  const c1 = stripShown ? await (await car(1)).getText() : "";
  const c2 = stripShown ? await (await car(2)).getText() : "";
  const swapAndSave = async (code) => {
    await browser.execute(
      (el) => el.click(),
      await browser.$(`button[aria-label="${code} を後ろへ"]`),
    );
    const editor = await browser.$('section[aria-label^="編成 "]');
    await browser.execute((el) => el.click(), await editor.$("button=保存"));
    await sleep(800);
  };
  await swapAndSave(c1);
  // 別のタブへ移って戻る（保存した並びを読み直す）
  await browser.execute((el) => el.click(), await browser.$('button[role="tab"]=貨車'));
  await sleep(500);
  await browser.execute((el) => el.click(), await browser.$('button[role="tab"]=編成'));
  await (
    await browser.$('[data-testid="car-2"]')
  )
    .waitForExist({ timeout: 10000 })
    .catch(() => undefined);
  const after1 = await (await car(1)).getText().catch(() => "");
  const after2 = await (await car(2)).getText().catch(() => "");
  check(
    stripShown && c1 !== "" && after1 === c2 && after2 === c1,
    `編成の並べ替えが保存される（${c1}・${c2} → ${after1}・${after2}）`,
  );
  const rulesBox = await browser.$('[aria-label="連結の検査"]');
  check(
    (await rulesBox.isExisting()) && (await rulesBox.getText()).includes("連結の規則"),
    "編成エディタに連結の規則の検査結果が出る",
  );
  const perf = await browser.$('[aria-label="編成の性能"]');
  check(
    (await perf.isExisting()) && (await perf.getText()).includes("換算両数"),
    "編成の性能に換算両数が出る",
  );
  await (await browser.$('[data-testid="car-0"]')).scrollIntoView().catch(() => undefined);
  await browser.saveScreenshot(resolve(shots, "13b2-consist-editor.png"));
  // 元の並びに戻す（後のダイヤの試験で使う）
  await swapAndSave(after1);

  // コンテナ（FT-302）：見本の 12ft コンテナをコンテナ車に積付ける。6 個目はデッキ長の違反で積めない
  const contTab = await browser.$('button[role="tab"]=コンテナ');
  await browser.execute((el) => el.click(), contTab);
  const contList = await browser.$('table[aria-label="コンテナの一覧"]');
  const contShown = await contList.waitForExist({ timeout: 15000 }).then(
    () => true,
    () => false,
  );
  check(
    contShown && (await contList.getText()).includes("CA-0010"),
    "見本のコンテナ（12ft 有蓋 10 個）が一覧に出る",
  );
  const pickC = async (nums) => {
    for (const n of nums) {
      await browser.execute((el) => el.click(), await browser.$(`input[aria-label="${n} を選ぶ"]`));
    }
  };
  await pickC(["CA-0001", "CA-0002", "CA-0003", "CA-0004", "CA-0005"]);
  await browser.execute((el) => el.click(), await browser.$("button=貨車に積付け"));
  const decks = async () =>
    await (await browser.$('table[aria-label="コンテナ車の積付け"]')).getText().catch(() => "");
  const stowed = await browser
    .waitUntil(async () => (await decks()).includes("19.4 / 20 m"), { timeout: 10000 })
    .then(
      () => true,
      () => false,
    );
  check(
    stowed,
    `12ft を 5 個積付けるとデッキ 20 m がほぼ埋まる（${(await decks()).split("\n").slice(0, 2).join(" ")}）`,
  );
  // 選んだ 5 個を外して、6 個目を同じ貨車へ
  await pickC(["CA-0001", "CA-0002", "CA-0003", "CA-0004", "CA-0005", "CA-0006"]);
  await browser.execute((el) => el.click(), await browser.$("button=貨車に積付け"));
  const tooLong = await browser
    .waitUntil(
      async () => (await (await browser.$("body")).getText()).includes("デッキ長を超えます"),
      { timeout: 10000 },
    )
    .then(
      () => true,
      () => false,
    );
  check(tooLong, "6 個目はデッキ長の違反で積めない");
  await browser.saveScreenshot(resolve(shots, "13d-containers.png"));

  // 海上コンテナ（FT-307）：背高 40ft は一般のコンテナ車に積めず、低床車に積むと通れる線路の限界が出る
  {
    const tab = async (name) =>
      browser.execute((el) => el.click(), await browser.$(`button[role="tab"]=${name}`));
    const pickSel = async (label, text) => {
      const el = await browser.$(`select[aria-label="${label}"]`);
      await el.waitForExist({ timeout: 10000 });
      // 右の欄の外に隠れていても選べるよう、値を入れて変更を知らせる
      await browser.execute(
        (e, t) => {
          const o = [...e.options].find((x) => x.textContent.includes(t));
          Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(
            e,
            o?.value ?? "",
          );
          e.dispatchEvent(new Event("change", { bubbles: true }));
        },
        el,
        text,
      );
    };
    // 前の版で作ったプロジェクトなので、海上コンテナと低床車の見本を足す
    await browser.execute((el) => el.click(), await browser.$("button=見本を追加"));
    const samples = await browser
      .waitUntil(
        async () =>
          (await (await browser.$('table[aria-label="コンテナ形式の一覧"]')).getText()).includes(
            "MC形 40ft 背高 海上",
          ),
        { timeout: 10000 },
      )
      .then(
        () => true,
        () => false,
      );
    check(samples, "コンテナの見本に海上コンテナ（20ft・40ft・40ft 背高）が入る");
    await tab("個体");
    await pickSel("追加する形式", "コキB形");
    const pre = await browser.$('input[aria-label="番号の頭"]');
    await pre.setValue("コキB ");
    await browser.execute((el) => el.click(), await browser.$("button=個体を追加"));
    await sleep(800);
    await tab("コンテナ");
    await pickSel("足す形式", "MC形");
    await (await browser.$('input[aria-label="足す個数"]')).setValue("1");
    await browser.execute((el) => el.click(), await browser.$("button=個体を足す"));
    const box = await browser.$('input[aria-label="MC-0001 を選ぶ"]');
    await box.waitForExist({ timeout: 10000 }).catch(() => undefined);
    // 前の手順の選択を外してから選ぶ
    for (const el of await browser.$$(
      'table[aria-label="コンテナの一覧"] input[type="checkbox"]',
    )) {
      if (await el.isSelected()) await browser.execute((e) => e.click(), el);
    }
    await browser.execute((el) => el.click(), box);
    await pickSel("積付ける貨車", "コキA 2（");
    await browser.execute((el) => el.click(), await browser.$("button=貨車に積付け"));
    const refused = await browser
      .waitUntil(
        async () =>
          (await (await browser.$("body")).getText()).includes("40ft 対応のコンテナ車が必要です"),
        { timeout: 10000 },
      )
      .then(
        () => true,
        () => false,
      );
    check(refused, "背高 40ft は一般のコンテナ車に積めない（40ft 対応が必要）");
    await pickSel("積付ける貨車", "コキB 1");
    await browser.execute((el) => el.click(), await browser.$("button=貨車に積付け"));
    const low = await browser
      .waitUntil(async () => (await decks()).includes("3.94 m（標準以上だけ）"), { timeout: 10000 })
      .then(
        () => true,
        () => false,
      );
    check(low, "低床のコンテナ車に積むと、積んだ高さと通れる線路（標準以上）が出る");
    await browser.execute(
      (el) => void el.scrollIntoView({ block: "center" }),
      await browser.$('table[aria-label="コンテナ車の積付け"]'),
    );
    await browser.saveScreenshot(resolve(shots, "13k-marine.png"));
  }

  // ダイヤ（T-405・T-502・T-401・T-402）：A駅→B駅の列車を作ると運行図表にスジが出る。同じ時刻に
  // もう1本作ると続行競合が一覧に出て、1本を消すと競合がなくなる
  await browser.execute(() => {
    window.location.hash = "#/ws/diagram";
  });
  const newTrain = await browser.$("button=新しい列車");
  await newTrain.waitForEnabled({ timeout: 15000 }).catch(() => undefined);
  const makeTrain = async (no, dep) => {
    await browser.execute((el) => el.click(), await browser.$("button=新しい列車"));
    const num = await browser.$('input[aria-label="列車番号"]');
    await num.waitForExist({ timeout: 10000 });
    await num.setValue(no);
    const depIn = await browser.$('input[aria-label="発車時刻"]');
    await depIn.clearValue();
    await depIn.setValue(dep);
    await browser.execute((el) => el.click(), await browser.$("button=列車を作る"));
    await browser.waitUntil(
      async () =>
        (
          await (await browser.$('table[aria-label="列車の一覧"]')).getText().catch(() => "")
        ).includes(no),
      { timeout: 15000 },
    );
  };
  const made = await makeTrain("8091", "10:00").then(
    () => true,
    () => false,
  );
  check(made, "A駅→B駅の列車を作ると一覧に出る");
  const diagramCanvas = await browser.$('canvas[aria-label="運行図表"]');
  check(
    made && (await diagramCanvas.getAttribute("data-trains")) === "1",
    "運行図表にスジが1本描かれる",
  );
  const timeTable = await browser.$('table[aria-label="列車 8091 の時刻"]');
  const ttText = (await timeTable.isExisting()) ? await timeTable.getText() : "";
  check(
    /10:00:00/.test(ttText) && /10:\d\d:\d[05]/.test(ttText),
    `時刻が走行計算から決まる（${ttText.replace(/\s+/g, " ")}）`,
  );
  const dock = async () =>
    await (await browser.$('section[aria-label="競合の一覧"]')).getText().catch(() => "");
  check((await dock()).includes("競合はありません"), "1本なら競合はない");
  await makeTrain("8093", "10:00").catch(() => undefined);
  const conflictShown = await browser
    .waitUntil(async () => (await dock()).includes("続行競合"), { timeout: 15000 })
    .then(
      () => true,
      () => false,
    );
  check(
    conflictShown,
    `同じ時刻の2本目で続行競合が一覧に出る（${(await dock()).split("\n").slice(0, 3).join(" ")}）`,
  );
  await browser.saveScreenshot(resolve(shots, "13c-diagram.png"));
  await browser.execute((el) => el.click(), await browser.$("button=列車を消す"));

  const cleared = await browser
    .waitUntil(async () => (await dock()).includes("競合はありません"), { timeout: 15000 })
    .then(
      () => true,
      () => false,
    );
  check(cleared, "1本を消すと競合がなくなる");
  // 自動調整（T-503）：B駅→A駅の上り 8092 を 10:01 に作ると、下り 8091 と B駅・A–B で競合する。
  // 「自動調整」で駅間の先後を決めると（8092 が B駅で待つ）、競合がなくなる
  await browser.execute((el) => el.click(), await browser.$("button=新しい列車"));
  {
    const num = await browser.$('input[aria-label="列車番号"]');
    await num.waitForExist({ timeout: 10000 });
    await num.setValue("8092");
    await browser.execute((el) => el.click(), await browser.$("label*=上り"));
    const sel = async (label, text) => {
      const el = await browser.$(`select[aria-label="${label}"]`);
      await el.selectByVisibleText(text);
    };
    await sel("始発駅", "B駅");
    await sel("終着駅", "A駅");
    const depIn = await browser.$('input[aria-label="発車時刻"]');
    await depIn.clearValue();
    await depIn.setValue("10:01");
    await browser.execute((el) => el.click(), await browser.$("button=列車を作る"));
  }
  const opposing = await browser
    .waitUntil(
      async () => !(await dock()).includes("競合はありません") && (await dock()).includes("8092"),
      {
        timeout: 15000,
      },
    )
    .then(
      () => true,
      () => false,
    );
  check(
    opposing,
    `上り 8092 を作ると競合が出る（${(await dock()).split("\n").slice(0, 2).join(" ")}）`,
  );
  // 解けない設定（始発の発車を遅らせない）にすると、原因と対策の候補が出て、ダイヤは変わらない（T-507）
  {
    await browser.execute((el) => el.click(), await browser.$("summary=調整の設定"));
    const origin = await browser.$("label*=始発の発車を遅らせてよい");
    await origin.waitForExist({ timeout: 5000 });
    await browser.execute((el) => el.click(), origin);
    await browser.execute((el) => el.click(), await browser.$("button=自動調整"));
    const box = await browser.$('section[aria-label="解決できない競合 1"]');
    const shown = await box.waitForExist({ timeout: 30000 }).then(
      () => true,
      () => false,
    );
    const text = shown ? await box.getText() : "";
    check(
      shown &&
        text.includes("始発の発車を遅らせない設定") &&
        text.includes("始発の発車を遅らせてよいことにする") &&
        text.includes("8092") &&
        !(await dock()).includes("競合はありません"),
      `解けない競合の原因と対策の候補が出る（${text.split("\n").slice(0, 8).join(" ")}）`,
    );
    await browser.saveScreenshot(resolve(shots, "13h-diagnosis.png"));
    // 対策をボタンで当てると、それを前提にした変更案ができる。却下するとダイヤは元のまま（T-508）
    await browser.execute((el) => el.click(), await browser.$("button=この対策で案を作る"));
    const panel = await browser.$('section[aria-label="変更案"]');
    await panel.waitForExist({ timeout: 30000 }).catch(() => undefined);
    const fixed = await panel.getText().catch(() => "");
    await browser.saveScreenshot(resolve(shots, "13i-fix-proposal.png"));
    await browser.execute((el) => el.click(), await browser.$("button=案1を却下"));
    const rejected = await browser
      .waitUntil(async () => !(await panel.isExisting()) && (await dock()).includes("8092"), {
        timeout: 10000,
      })
      .then(
        () => true,
        () => false,
      );
    check(
      fixed.includes("この案の前提：始発の発車を遅らせてよいことにする") &&
        rejected &&
        !(await dock()).includes("競合はありません"),
      "対策をボタンで当てた変更案ができ、却下すると競合のある元のダイヤのまま",
    );
    await browser.execute((el) => el.click(), origin);
    await browser.execute((el) => el.click(), await browser.$("summary=調整の設定"));
  }
  await browser.execute((el) => el.click(), await browser.$("button=自動調整"));
  {
    // 変更案（T-508）：採用するまでダイヤは変わらず、図には今のスジ（灰色）と案を重ねる
    const panel = await browser.$('section[aria-label="変更案"]');
    await panel.waitForExist({ timeout: 20000 }).catch(() => undefined);
    const text = await panel.getText().catch(() => "");
    const cv = await browser.$('canvas[aria-label="運行図表"]');
    const [ghosts, after] = [
      Number(await cv.getAttribute("data-ghosts")),
      await cv.getAttribute("data-conflicts"),
    ];
    check(
      text.includes("★推奨") &&
        text.includes("8092") &&
        ghosts > 0 &&
        after === "0" &&
        !(await dock()).includes("競合（0）"),
      `「自動調整」で変更案が出て、図に重なる（灰色のスジ ${ghosts} 本。${text.split("\n")[0]}）`,
    );
    await browser.saveScreenshot(resolve(shots, "13e-adjust.png"));
    await browser.execute((el) => el.click(), await browser.$("button=案1を採用"));
    const accepted = await browser
      .waitUntil(async () => (await dock()).includes("競合はありません"), { timeout: 20000 })
      .then(
        () => true,
        () => false,
      );
    check(accepted && !(await panel.isExisting()), "変更案を採用すると競合がなくなる");
    await browser.saveScreenshot(resolve(shots, "13j-accepted.png"));
  }

  // 時刻表グリッド（T-404）：キーボードだけで時刻を入れて直す
  await browser.execute((el) => el.click(), await browser.$('button[role="tab"]*=時刻表'));
  // 図表を押した列車（上り）に合わせて向きが変わっていることがあるので、下りを選ぶ
  await browser
    .execute((el) => el.click(), await browser.$('button[role="tab"]=下り'))
    .catch(() => undefined);
  const ttCell = await browser.$('[data-testid="tt-8091-3"]');
  const gridShown = await ttCell.waitForExist({ timeout: 10000 }).then(
    () => true,
    () => false,
  );
  check(gridShown, "下ドックの「時刻表」に列車の列が出る");
  if (gridShown) {
    await ttCell.click();
    const cellText = async (id) =>
      (await (await browser.$(`[data-testid="${id}"]`)).getText()).trim();
    const waitCell = (id, want) =>
      browser
        .waitUntil(async () => (await cellText(id)).includes(want), { timeout: 15000 })
        .then(
          () => true,
          () => false,
        );
    await browser.keys(["1", "0", "3", "0", "Enter"]);
    const typed = await waitCell("tt-8091-3", "10:30");
    check(
      typed,
      `キーボードで始発の時刻を 1030 と打つと 10:30 になる（${await cellText("tt-8091-3")}）`,
    );
    await browser.keys(["+", "2", "Enter"]);
    const shifted = await waitCell("tt-8091-3", "10:32");
    const arrB = await cellText("tt-8091-4");
    check(
      shifted && arrB.startsWith("10:3"),
      `+2 で2分遅らせると終着の時刻もついてくる（B駅 ${arrB}）`,
    );
    // 終着より前の到着は誤り：編集のまま残り、Esc で取り消せる
    await browser.keys(["ArrowDown", "9", "1", "5", "Enter"]);
    await sleep(1000);
    const stillEditing = await (await browser.$('[data-testid="tt-8091-4"] input')).isExisting();
    const ttErr = await browser.execute(() =>
      document.body.innerText.includes("の着を 09:15:00 にはできません"),
    );
    await browser.keys(["Escape"]);
    await sleep(300);
    check(
      stillEditing && ttErr && (await cellText("tt-8091-4")) === arrB,
      "早すぎる到着はエラーで、Esc で取り消すと元のまま",
    );
    await browser.saveScreenshot(resolve(shots, "13f-timetable-grid.png"));
  }

  // スジのドラッグ（T-406）：8091 のスジを右へドラッグ → 15 秒単位でずれて保存される。ダブルクリックで時刻表を開く
  {
    const ttDep = async () =>
      (await (await browser.$('[data-testid="tt-8091-3"]')).getText()).trim();
    const toMs = (t) => {
      const m = /(\d+):(\d+)(?::(\d+))?/.exec(t);
      return m ? (Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3] ?? 0)) * 1000 : NaN;
    };
    await (await browser.$('[data-testid="tt-8091-1"]')).click().catch(() => undefined);
    const dc = await browser.$('canvas[aria-label="運行図表"]');
    await browser
      .waitUntil(async () => !!(await dc.getAttribute("data-grab-move")), { timeout: 10000 })
      .catch(() => undefined);
    const grabAt = (await dc.getAttribute("data-grab-move")) ?? "";
    const depBefore = toMs(await ttDep().catch(() => ""));
    let depAfter = NaN;
    if (grabAt) {
      const [gx, gy] = grabAt.split(",").map(Number);
      const rect = await browser.execute((el) => {
        const r = el.getBoundingClientRect();
        return { left: r.left, top: r.top };
      }, dc);
      const px = Math.round(rect.left + gx);
      const py = Math.round(rect.top + gy);
      await browser.performActions([
        {
          type: "pointer",
          id: "mouse",
          parameters: { pointerType: "mouse" },
          actions: [
            { type: "pointerMove", origin: "viewport", x: px, y: py },
            { type: "pointerDown", button: 0 },
            { type: "pointerMove", origin: "viewport", x: px + 20, y: py, duration: 100 },
            { type: "pointerMove", origin: "viewport", x: px + 60, y: py, duration: 200 },
            { type: "pointerUp", button: 0 },
          ],
        },
      ]);
      await browser.releaseActions();
      await browser
        .waitUntil(async () => toMs(await ttDep()) !== depBefore, { timeout: 15000 })
        .catch(() => undefined);
      depAfter = toMs(await ttDep());
    }
    const moved = depAfter - depBefore;
    check(
      moved > 0 && moved % 15000 === 0,
      `スジのドラッグで列車が 15 秒単位でずれて保存される（${moved / 1000} 秒）`,
    );
    await browser.saveScreenshot(resolve(shots, "13g-diagram-drag.png"));
    // 競合の一覧に戻してから、スジのダブルクリックで時刻表を開く
    await browser.execute((el) => el.click(), await browser.$('button[role="tab"]*=競合'));
    const grabAt2 = (await dc.getAttribute("data-grab-move")) ?? "";
    if (grabAt2) {
      const [gx, gy] = grabAt2.split(",").map(Number);
      const r2 = await browser.execute((el) => {
        const r = el.getBoundingClientRect();
        return { left: r.left, top: r.top };
      }, dc);
      const qx = Math.round(r2.left + gx);
      const qy = Math.round(r2.top + gy);
      await browser.performActions([
        {
          type: "pointer",
          id: "mouse",
          parameters: { pointerType: "mouse" },
          actions: [
            { type: "pointerMove", origin: "viewport", x: qx, y: qy },
            { type: "pointerDown", button: 0 },
            { type: "pointerUp", button: 0 },
            { type: "pointerDown", button: 0 },
            { type: "pointerUp", button: 0 },
          ],
        },
      ]);
      await browser.releaseActions();
    }
    const opened = await (
      await browser.$('[data-testid="tt-8091-3"]')
    )
      .waitForExist({ timeout: 5000 })
      .then(
        () => true,
        () => false,
      );
    check(opened, "スジのダブルクリックで時刻表が開く");
  }

  // 工場配置エディタ（FT-206・FT-211）：形を描いてセメント工場を置く → 能力＝面積×係数 → 詳細 → 種類・名前を直す → 消す
  await browser.execute(() => {
    window.location.hash = "#/ws/industry";
  });
  await (await browser.$('[aria-label="拠点を置く"]')).waitForExist({ timeout: 15000 });
  await browser.pause(1500);
  // 工場の大きさ（数百 m）になるまで拡大する（拡大率 15 前後）
  for (let i = 0; i < 12; i++) {
    await (await browser.$(".maplibregl-ctrl-zoom-in")).click();
    await browser.pause(400);
  }
  await browser.pause(800);
  await (await browser.$("button=形を描き始める")).click();
  const mapCanvas = await browser.$(".maplibregl-canvas");
  for (const [x, y] of [
    [-80, -60],
    [80, -60],
    [80, 60],
    [-80, 60],
  ]) {
    await mapCanvas.click({ x, y });
    await browser.pause(250);
  }
  const drawing = await (await browser.$('[data-testid="site-drawing"]')).getText();
  check(drawing.includes("4 点"), `地図のクリックで頂点を足す（${drawing}）`);
  await (await browser.$("button=拠点を確定")).click();
  const firstSite = await browser.$('[data-testid="site-list"] li button');
  const placed = await firstSite.waitForExist({ timeout: 10000 }).then(
    () => true,
    () => false,
  );
  check(placed && (await firstSite.getText()).includes("セメント工場1"), "形を描いて工場を置ける");
  const numOf = (t) => Number((t.match(/[\d,]+(\.\d+)?/) ?? ["NaN"])[0].replace(/,/g, ""));
  const areaM2 = numOf(await (await browser.$('[data-testid="site-area"]')).getText());
  const capT = numOf(await (await browser.$('[data-testid="site-capacity"]')).getText());
  check(
    areaM2 > 0 && Math.abs(capT - areaM2 * 0.004) <= Math.max(1, areaM2 * 0.004 * 0.001),
    `能力 ＝ 面積 × 係数（${areaM2} m² × 0.004 ＝ ${capT} t/日）`,
  );
  const det = await browser.$('[data-testid="site-detail"]');
  const detShown = await det.waitForExist({ timeout: 10000 }).then(
    () => true,
    () => false,
  );
  check(
    detShown && (await (await browser.$('[data-testid="site-outlook"]')).isExisting()),
    "工場を選ぶと詳細（入出荷・見通し）が出る",
  );
  await browser.saveScreenshot(resolve(shots, "14-industry-site.png"));
  // 種類を製紙工場に、名前を変えて保存
  await (await browser.$('input[aria-label="拠点の名前"]')).setValue("湾岸製紙");
  const kindSel = await browser.$('select[aria-label="拠点の種類"]');
  await kindSel.selectByAttribute("value", "paper_mill");
  await (await browser.$("button=拠点を保存")).click();
  const renamed = await browser
    .waitUntil(
      async () => {
        const t = await (await browser.$('[data-testid="site-list"]')).getText();
        return t.includes("湾岸製紙") && t.includes("製紙工場");
      },
      { timeout: 10000 },
    )
    .then(
      () => true,
      () => false,
    );
  const capPaper = numOf(await (await browser.$('[data-testid="site-capacity"]')).getText());
  check(
    renamed && Math.abs(capPaper - areaM2 * 0.002) <= Math.max(1, areaM2 * 0.002 * 0.001),
    `種類・名前を直せる（製紙工場 ${capPaper} t/日）`,
  );
  // 消す
  await (await browser.$("button=拠点を消す")).click();
  const gone = await browser
    .waitUntil(async () => !(await (await browser.$('[data-testid="site-list"]')).isExisting()), {
      timeout: 10000,
    })
    .then(
      () => true,
      () => false,
    );
  check(gone, "工場を消せる");

  // 港（FT-212・FT-213）：港データを取り込む → 港を選ぶと詳細（ふ頭・定期便・出典）→ 地方港湾を使うようにする
  await (await browser.$("button*=港データを取り込む")).click();
  const portList = await browser.$('[data-testid="port-list"]');
  const imported = await portList.waitForExist({ timeout: 10000 }).then(
    () => true,
    () => false,
  );
  check(
    imported && (await portList.$$("li")).length === 4,
    "港データを取り込める（架空の港 4 つ）",
  );
  await (await browser.$("button*=架空湾港")).click();
  const pd = await browser.$('[data-testid="port-detail"]');
  const pdShown = await pd.waitForExist({ timeout: 10000 }).then(
    () => true,
    () => false,
  );
  const liner = pdShown ? await (await browser.$('[data-testid="port-liner"]')).getText() : "";
  const portAttr = pdShown
    ? await (await browser.$('[data-testid="port-attribution"]')).getText()
    : "";
  check(
    pdShown && liner.includes("締切") && portAttr.includes("OpenStreetMap"),
    `港を選ぶと詳細が出る（${liner}）`,
  );
  await browser.saveScreenshot(resolve(shots, "15-port-detail.png"));
  const smallPort = await browser.$("button*=小架空港");
  await smallPort.scrollIntoView({ block: "center" });
  await smallPort.click();
  await browser.pause(800);
  const useCb = await browser.$('input[aria-label="港を使う"]');
  await useCb.scrollIntoView({ block: "center" });
  await useCb.click();
  // 通知（トースト）が下の欄に重なるので、ボタンは直接押す
  const savePort = await browser.$("button=港の調整を保存");
  await browser.execute((el) => el.click(), savePort);
  const enabledNow = await browser
    .waitUntil(
      async () =>
        !(await (await browser.$('[data-testid="port-list"]')).getText()).includes("使わない"),
      {
        timeout: 10000,
      },
    )
    .then(
      () => true,
      () => false,
    );
  check(enabledNow, "地方港湾を使うようにできる");
  check(!(await browser.$("button*=港を置く").isExisting()), "港を新しく置く操作はない");

  // 下絵の採用（FT-207・FT-208・FT-210）：架空湾港を一覧で選ぶと地図が港へ移る（拡大率 14）。
  // 架空の製鉄所の敷地（1,000 m × 600 m、min_zoom 12）は港の 2,900 m 西・100 m 南 →
  // 拡大率 12（タイル 512 px で 15.56 m/px）で画面の中心から (-186, +6) px（CI の狭い幅にも余裕で収まる）
  const jsClick = async (el) => browser.execute((e) => e.click(), el);
  await jsClick(await browser.$("button*=架空湾港"));
  await browser.pause(1000);
  // 拡大率 14 → 12 に 2 段階引く
  const zoomOut = await browser.$(".maplibregl-ctrl-zoom-out");
  await zoomOut.click();
  await browser.pause(600);
  await zoomOut.click();
  await browser.pause(2000);
  const canvas2 = await browser.$(".maplibregl-canvas");
  await canvas2.click({ x: -186, y: 6 });
  const adoptPanel = await browser.$('[data-testid="underlay-adopt"]');
  const adoptShown = await adoptPanel.waitForExist({ timeout: 10000 }).then(
    () => true,
    () => false,
  );
  const hintsText = adoptShown
    ? await (await browser.$('[data-testid="underlay-hints"]')).getText()
    : "";
  const ulArea = adoptShown
    ? await (await browser.$('[data-testid="underlay-area"]')).getText()
    : "";
  check(
    adoptShown && hintsText.includes("製鉄所"),
    `下絵を押すと採用パネル（${ulArea}、候補 ${hintsText}）`,
  );
  await browser.saveScreenshot(resolve(shots, "16-underlay-adopt.png"));
  // 分割して採用：敷地の中央（x = -186、y = -13..+26）を南北に切る
  await jsClick(await browser.$("button=分割して採用"));
  await canvas2.click({ x: -186, y: 45 });
  await browser.pause(300);
  await canvas2.click({ x: -186, y: -30 });
  await browser.pause(300);
  await jsClick(await browser.$("button=切る"));
  const totalEl = await browser.$('[data-testid="underlay-parts-total"]');
  const cutOk = await totalEl.waitForExist({ timeout: 10000 }).then(
    () => true,
    () => false,
  );
  const totalText = cutOk ? await totalEl.getText() : "";
  const m2 = (t) => [...t.matchAll(/([\d,]+) m²/g)].map((x) => Number(x[1].replace(/,/g, "")));
  const [sumParts, ulM2] = m2(totalText);
  check(cutOk && Math.abs(sumParts - ulM2) <= 1, `分割後の面積の合計が元と一致（${totalText}）`);
  await browser.saveScreenshot(resolve(shots, "17-underlay-split.png"));
  await jsClick(await browser.$("button=区画ごとに採用"));
  const siteList2 = await browser.$('[data-testid="site-list"]');
  const two = await browser
    .waitUntil(
      async () => (await siteList2.isExisting()) && (await siteList2.$$("li")).length === 2,
      { timeout: 10000 },
    )
    .then(
      () => true,
      () => false,
    );
  check(two, "切った区画ごとに工場ができる（2 か所）");
  // 範囲を指定して一括採用：工業地帯全体（x = -218..-64、y = -129..+26）を囲み、1つ除外してまとめて採用
  await jsClick(await browser.$("button=範囲を描く"));
  for (const [x, y] of [
    [-250, -155],
    [-40, -155],
    [-40, 55],
    [-250, 55],
  ]) {
    await canvas2.click({ x, y });
    await browser.pause(250);
  }
  await jsClick(await browser.$("button=候補を一覧にする"));
  const bulkTable = await browser.$('[data-testid="underlay-bulk"]');
  const listed = await bulkTable.waitForExist({ timeout: 10000 }).then(
    () => true,
    () => false,
  );
  const checked = listed
    ? await browser.$$('[data-testid="underlay-bulk"] input[type="checkbox"]:checked')
    : [];
  if (checked.length > 0) await jsClick(checked[0]);
  const bulkBtn = await browser.$("button*=まとめて採用");
  const nBulk = Number(((await bulkBtn.getText()).match(/（(\d+)）/) ?? [0, "0"])[1]);
  await jsClick(bulkBtn);
  const grown = await browser
    .waitUntil(
      async () =>
        (await (await browser.$('[data-testid="site-list"]')).$$("li")).length === 2 + nBulk,
      {
        timeout: 10000,
      },
    )
    .then(
      () => true,
      () => false,
    );
  check(
    listed && nBulk > 0 && grown,
    `範囲の一覧で除外した結果どおりに工場ができる（${nBulk} か所）`,
  );
  // FT-210：画面のどこにも架空の社名（合成の下絵DB の名称）が出ない
  const pageText = await browser.execute(() => document.body.innerText);
  const leaked = [
    "架空製鉄所",
    "湾岸工場",
    "食品容器",
    "ダミー運輸",
    "サンプル工業",
    "架空セメント",
    "架空火力発電所",
  ].filter((n) => pageText.includes(n));
  check(leaked.length === 0, `下絵・候補に社名が出ない（${leaked.join("・") || "なし"}）`);

  // 貨物駅の構内（FT-401）：B駅に引き込み線とコンテナホームを足す → 両方の区画・荷役区間・ホームが出る → 開き直しても残る
  {
    const setVal = async (label, text) => {
      const el = await browser.$(`[aria-label="${label}"]`);
      await el.waitForExist({ timeout: 10000 });
      await browser.execute(
        (e, t) => {
          const list = e instanceof HTMLSelectElement;
          const v = list ? ([...e.options].find((x) => x.textContent.includes(t))?.value ?? "") : t;
          const proto = list ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
          Object.getOwnPropertyDescriptor(proto, "value").set.call(e, v);
          e.dispatchEvent(new Event(list ? "change" : "input", { bubbles: true }));
        },
        el,
        text,
      );
    };
    const openB = async () => {
      await browser.execute(() => {
        window.location.hash = "#/ws/station";
      });
      await setVal("駅を選ぶ", "B駅");
      await (
        await browser.$('section[aria-label="貨物駅の構内"]')
      ).waitForExist({ timeout: 10000 });
    };
    const has = (...words) =>
      browser
        .waitUntil(
          async () => {
            const z = await browser.$('ul[aria-label="構内の区画"]');
            if (!(await z.isExisting())) return false;
            const t = await browser.execute((e) => e.textContent, z);
            return words.every((w) => t.includes(w));
          },
          { timeout: 15000 },
        )
        .then(
          () => true,
          () => false,
        );
    const put = async () => {
      const b = await browser.$("button=区画を置く");
      await browser.waitUntil(async () => b.isEnabled(), { timeout: 10000 });
      await jsClick(b);
    };
    await openB();
    // 引き込み線は1番線の空いている側へ。ホーム（330 m〜）にかかる範囲は断られる
    await jsClick(await browser.$("summary=区画を足す"));
    await setVal("足す区画", "引き込み線");
    await put();
    const refused = await browser
      .waitUntil(async () => (await body.getText()).includes("と重なります"), { timeout: 10000 })
      .then(
        () => true,
        () => false,
      );
    check(refused, "ほかの線路やホームと重なる区画は、理由を出して断る");
    await setVal("区画の始まり", "30");
    await setVal("区画の終わり", "310");
    await put();
    const siding = await has("引き込み線：1 本");
    // コンテナホームは待避線（2番線）の外側へ
    await setVal("足す区画", "コンテナホーム");
    await setVal("分岐元の線路", "2番線");
    await setVal("区画の始まり", "80");
    await setVal("区画の終わり", "360");
    await setVal("区画のつなぎ方", "始まりの側だけ");
    await put();
    const both = await has("引き込み線：1 本", "コンテナホーム：2 本");
    check(siding && both, "1つの駅に引き込み線とコンテナホームの両方を置ける");
    const bands = async () => [
      (await browser.$$('[data-testid^="facility-spot-"]')).length,
      (await browser.$$('[data-testid^="facility-dock-"]')).length,
    ];
    const drawn = await browser
      .waitUntil(async () => (await bands()).every((n) => n > 0), { timeout: 10000 })
      .then(
        () => true,
        () => false,
      );
    check(drawn, `配線図に荷役区間とコンテナホームの帯が出る（${(await bands()).join("・")} 本）`);
    await browser.execute(() => {
      document
        .querySelector('section[aria-label="貨物駅の構内"]')
        ?.scrollIntoView({ block: "start" });
    });
    await browser.pause(800);
    await browser.saveScreenshot(resolve(shots, "13l-facility.png"));
    // トップから開き直す（保存したファイルから読み直す）。開き終わると作業画面へ移るので、それを待つ
    await browser.execute(() => {
      window.location.hash = "#/";
    });
    await (await browser.$("button=開く…")).click();
    await browser.waitUntil(
      async () => (await browser.execute(() => window.location.hash)).startsWith("#/ws"),
      { timeout: 20000 },
    );
    await openB();
    check(
      await has("引き込み線：1 本", "コンテナホーム：2 本"),
      "開き直しても、引き込み線とコンテナホームが線路として残る",
    );
  }
} catch (e) {
  if (browser) await browser.saveScreenshot(resolve(shots, "99-failed.png")).catch(() => undefined);
  console.error("スモークの実行に失敗:", e);
  if (browser) await printState(browser);
  failed++;
} finally {
  if (browser) await browser.deleteSession().catch(() => undefined);
  driver.kill();
  rmSync(project, { force: true });
}
console.log(failed === 0 ? "起動スモーク：すべて合格" : `起動スモーク：不合格 ${failed} 件`);
process.exit(failed === 0 ? 0 : 1);

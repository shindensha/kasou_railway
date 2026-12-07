# kasou_railway（創造鉄路・創造貨物鉄路）

実在の日本地図の上で鉄道を建設・運行する2Dシミュレーターのモノレポ。リポジトリ：<https://github.com/shindensha/kasou_railway>。現在は **創造貨物鉄路**（`apps/freight`）を先に作っている（工程表：[docs/freight_design/F19_roadmap.md](docs/freight_design/F19_roadmap.md)）。旅客の創造鉄路は後回し。

| 役割 | 担当 |
|---|---|
| 設計 | ChatGPT Work（設計書：`docs/`） |
| 実装 | Claude |
| 検証 | Gemini（手順：[docs/verification/README.md](docs/verification/README.md)） |
| 最終判断 | ユーザー |

## 構成

```text
kasou_railway/
├─ docs/                      … 設計書（design＝創造鉄路、freight_design＝創造貨物鉄路）、技術検証（spikes）
├─ apps/
│  └─ freight/                … 創造貨物鉄路（Tauri 2 + React + TypeScript）
│     ├─ src/                 … 画面（React）
│     ├─ src-tauri/           … アプリ本体（Rust）。CSP・権限は tauri.conf.json / capabilities/
│     └─ e2e/                 … 起動スモーク（WebDriver）
├─ packages/
│  └─ ui-core/                … 共有UI：画面骨格・トースト・エラーダイアログ・IPC の型・フレーム計測
├─ crates/
│  ├─ shared/                 … 共有コア（製品固有の知識を持たない）
│  │  ├─ rail-core            … ID・時刻・距離・エラー型・決定論的乱数・コマンド（Undo/Redo）
│  │  ├─ rail-store           … SQLite・スキーマ版管理・移行（共通＋製品拡張、CR-09）
│  │  ├─ rail-net             … 外部通信の許可リスト（国土地理院のタイルのみ）
│  │  ├─ rail-opt             … 最適化（MILP ソルバの抽象と HiGHS 実装）
│  │  └─ rail-app-support     … ローカルログ・クラッシュ記録（外部送信なし）
│  ├─ freight/                … 創造貨物鉄路の固有部（freight-world、app-service-freight）
│  └─ tools/railsim-cli       … ヘッドレス実行（CI・検証用）
├─ fixtures/                  … テスト用プロジェクトと期待値
├─ tools/                     … trace 検査（trace/）、CI 用の検査（ci/）
└─ .github/                   … CI（ci-shared.yml・ci-freight.yml）、PR・Issue テンプレート
```

依存は **共有 → 製品** の一方向（`crates/shared/*` が `freight-*` に依存したら CI が失敗する）。

## 開発環境（Windows 11）

1. **Visual Studio 2022 Build Tools**（「C++ によるデスクトップ開発」）… Tauri と HiGHS のビルドに必要
2. **CMake**（3.20 以上）… HiGHS のビルドに必要（`rail-opt` を作るときだけ）
3. **Rust**：<https://rustup.rs> の rustup。版は `rust-toolchain.toml`（1.97.0）で固定され、初回に自動で入る
4. **Node.js 22** と **pnpm 10**：`corepack enable` のあと `corepack prepare pnpm@10 --activate`
5. WebView2 ランタイム（Windows 11 は標準搭載）

```powershell
pnpm install                 # 画面側の依存
cargo build --workspace      # Rust 側（初回は HiGHS のビルドで数分かかる）
pnpm freight:dev             # 創造貨物鉄路を開発モードで起動
pnpm freight:build           # 配布用ビルド（NSIS インストーラ）
```

## 検査

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                       # Rust の単体・結合テスト
pnpm -r typecheck ; pnpm -r test             # 画面側の型検査と Vitest
python tools/trace/trace_check.py            # 要件→タスク→コードの欠落
python tools/ci/check_deps.py                # crate の依存の向き
cargo run -p railsim-cli -- run fixtures/freight/mini.krf --json   # 決定論の確認（期待値：fixtures/freight/mini.expected.json）
cargo run -p rail-opt --release --example solver_spike             # ソルバの性能（T-012）
```

起動スモーク（アプリを実際に起動して画面を確かめる）：`cargo install tauri-driver` と、WebView2 と同じ版の Microsoft Edge Driver を用意し、
`pnpm --filter @kasou/freight tauri build --no-bundle` のあと `pnpm --filter @kasou/freight e2e`。画面写真は `apps/freight/e2e/screenshots/`。

## 決まりごと

- **通信**：アプリが接続してよいのは国土地理院のタイル（`https://cyberjapandata.gsi.go.jp/xyz/…`）だけ。WebView には http・fs・shell の権限を渡さない。地図タイルはキャッシュしない。
- **決定論**：時刻は i64 ミリ秒。乱数は `rail_core::rng::SeedTree` から名前で派生させる。`HashMap` の反復順に依存しない。同じ入力からは同じ出力（CI で確認）。
- **エラー**：`E-<領域>-<番号>`（例 `E-DAT-004`）＋日本語の説明。`unwrap()` は禁止（テストのみ可）。
- **保存形式**：`.krf`（application_id `KRF1`）。版は `schema_versions` に部品ごと（`shared`・`freight`）。配布後のスキーマ変更は必ず移行（`V{n}__*.sql`）として足す。
- **トレーサビリティ**：実装したコードとテストに `trace: <タスクID>` の印を付け、進捗は `docs/freight_design/trace/progress.csv` に記録する。
- **ログ**：`%LOCALAPPDATA%\kasou_railway\freight\logs\`（JSON Lines、7日・100MB）。クラッシュ記録は同じ場所の `crash\`。外部には送らない。

# 検証の進め方（共通）

| 項目 | 内容 |
|---|---|
| 対象 | 創造貨物鉄路（`apps/freight`）と共有コア（`crates/shared`、`packages/ui-core`） |
| 検証担当 | Gemini |
| 実装担当 | Claude |
| 最終判断 | ユーザー |
| リポジトリ | <https://github.com/shindensha/kasou_railway> |
| 段階ごとの検査項目 | [M1.md](M1.md)・[M2.md](M2.md)・[M3.md](M3.md)・[M4.md](M4.md)・[M5.md](M5.md)（以降も段階ごとに追加する） |

## 1. 検証で見るもの

| 資料 | 場所 | 使いみち |
|---|---|---|
| 受け入れ条件 | `docs/design/trace/tasks.csv`（共有コア T-xxx）、`docs/freight_design/trace/tasks.csv`（貨物 FT-xxx）の `acceptance` 列 | 合否の基準。**これに書かれていないことで不合格にしない**（気づいたことは「指摘」として別に報告する） |
| 要件 | 同じフォルダの `requirements.csv`、`docs/freight_design/F00_requirements.md` | 受け入れ条件の背景 |
| 進捗 | `docs/freight_design/trace/progress.csv` | どのタスクが「実装済み（検証待ち）」か |
| 工程表 | `docs/freight_design/F19_roadmap.md` | 段階と順序 |
| 設計 | `docs/freight_design/`（貨物）、`docs/design/`（共有コアの元の設計） | 仕様の確認 |
| CI の結果 | GitHub の Actions タブ（`ci-shared`、`ci-freight`）と、各実行の Artifacts | 自動検査の結果・JUnit XML・画面写真 |

## 2. 手順

1. **対象を決める**：`progress.csv` で状態が「実装済み」のタスクを拾い、段階の検査項目（例 [M1.md](M1.md)）を開く。
2. **自動検査を確かめる**：対象のコミットで `ci-shared` と `ci-freight` の全ジョブが成功しているか。失敗していれば、その時点で「不合格（CI 失敗）」として報告し、ログの該当箇所を添える。
3. **手元で確かめる**：検査項目のうち「実機」と書いたものは Windows の PC で行う（ユーザーの PC。コマンドの実行をユーザーに頼む場合は、そのまま貼れる形で渡す）。
4. **コードを読む**：§4 の共通チェックリストと、段階ごとの重点項目を確認する。
5. **判定して記録する**：§5 の様式で結果を書き、ユーザーに報告する。

## 3. 判定

| 判定 | 意味 | その後 |
|---|---|---|
| 合格 | 受け入れ条件をすべて満たす | ユーザーの承認後、`progress.csv` の状態を「完了」にする |
| 条件付き合格 | 受け入れ条件は満たすが、直すべき軽微な点がある | 状態は「完了」にし、指摘を Issue にする |
| 不合格 | 受け入れ条件を満たさない、または重大な不具合がある | Issue を起こし、Claude が直す。状態は「実装中」に戻す |
| 判定保留 | 環境の問題などで確かめられない | 理由と、確かめるのに必要なものを書く |

- 不具合の重大度は Issue テンプレート（`.github/ISSUE_TEMPLATE/bug.yml`）の4段階に従う。**致命的**（落ちる・データが壊れる）と**重大**（機能が使えない）は不合格とする。
- 「既知の限界」（各段階の検査項目に書く）に当たるものは、不具合として扱わない。

## 4. 共通チェックリスト（すべての変更で見る）

| 観点 | 確認すること |
|---|---|
| 対応関係 | 変更がどのタスクのものか分かる（PR の記入欄）。実装・テストに `trace: <タスクID>` の印がある |
| 通信 | 新しい外部通信が増えていない。接続先は国土地理院のタイル（`https://cyberjapandata.gsi.go.jp/xyz/…`）だけ。`tauri.conf.json` の CSP、`capabilities/` の権限、`tauri-plugin-http`・`-fs`・`-shell` の追加がないか |
| 決定論 | 時刻は `SimTime`（i64 ミリ秒）。乱数は `rail_core::rng::SeedTree` から派生。`HashMap`・`HashSet` の反復順で結果が変わらない。浮動小数の合計は順序を固定（必要なら `KahanSum`） |
| エラー | `unwrap()`・`expect()` を本体コードで使っていない（テストは可）。利用者に出すエラーは `E-<領域>-<番号>` と日本語の文 |
| 保存形式 | スキーマを変えたら移行（`V{n}__*.sql`）を足している。古い版のファイルが開ける。配布前は V1 の直接編集も可（現在は配布前） |
| 依存 | 共有 crate が製品の crate に依存しない。計算側の crate が `tauri`・`web-sys` に依存しない（`tools/ci/check_deps.py`） |
| テスト | 受け入れ条件に対応するテストがある。正常系だけでなく、失敗・境界のテストがある |
| 画面 | 表示する文言は日本語。地図を表示する画面では出典「国土地理院」が常に見える |
| 個人情報 | ログにユーザー名入りのパスが残らない（`%USERPROFILE%` に置き換わる）。ログ・記録を外部に送らない |
| 新しい依存 | ライセンスを確認する。MIT・Apache-2.0・BSD・ISC・Zlib などは可。GPL・AGPL などはユーザーに相談 |

## 5. 報告の様式

結果は `docs/verification/results/<段階>-<日付>.md`（例 `M1-2026-12-10.md`）に書き、要点をユーザーに伝える。

```markdown
# M1 検証結果（2026-12-10）

- 対象コミット：<SHA>
- 検証環境：Windows 11 <版>、CPU <型番>、メモリ <GB>、画面 <解像度・リフレッシュレート>
- CI：ci-shared <成功/失敗>、ci-freight <成功/失敗>（実行URL）

| タスク | 判定 | 根拠（実施した確認） | 指摘・Issue |
|---|---|---|---|
| T-001 | 合格 | CI で pnpm i・cargo build 成功（URL） | なし |
| … | … | … | … |

## 指摘（合否に関係しない気づき）

## ユーザーに判断してほしいこと
```

## 6. コマンド早見表（Windows・PowerShell）

```powershell
pnpm install
cargo build --workspace
cargo test --workspace                       # Rust のテスト（初回は HiGHS のビルドで数分）
cargo test -p rail-store --test open_migrate # 特定のテストファイルだけ
pnpm -r typecheck ; pnpm -r test             # 画面側
python tools/trace/trace_check.py            # 要件→タスク→コードの欠落
python tools/ci/check_deps.py                # crate の依存の向き
pnpm freight:dev                             # 開発モードで起動
pnpm --filter @kasou/freight tauri build     # 配布用ビルド（target\release\bundle\nsis\ にインストーラ）
```

ログ：`%LOCALAPPDATA%\kasou_railway\freight\logs\freight.<日付>.jsonl`、クラッシュ記録：`%LOCALAPPDATA%\kasou_railway\freight\crash\crash-*.json`

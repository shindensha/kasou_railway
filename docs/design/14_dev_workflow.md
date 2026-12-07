# 14 開発・テスト体制設計書（Claude × ChatGPT × GitHub）

| 文書ID | DES-14 | 関連要件 | DEV-001〜005, NFR-008/009 |
|---|---|---|---|

---

## 1. 役割

| 担当 | 役割 | 成果物 |
|---|---|---|
| ユーザー | 最終的な仕様決定、未決定事項の判断、実機確認（RM-xx）、マージ承認 | 決定記録（Issue）、実機確認報告 |
| ChatGPT Work（設計） | 設計書の作成・改訂、タスクの起票内容の作成 | `docs/design/`、タスクIssue本文 |
| Claude（Claude Code、実装） | タスクの実装、単体テスト、PR作成、指摘の修正 | ブランチ、PR、テスト |
| ChatGPT（Work/Codex等、検証） | 仕様との整合レビュー、テスト実行・CI結果の検証、再現手順付きの不具合報告、合否判定 | レビューコメント、Bug Issue、検証レポート |

> 本書は、設計担当と検証担当を分けることで、実装者が自分の作業を自己採点しない体制を作る。

## 2. ワークフロー（DEV-001）

```mermaid
sequenceDiagram
  participant U as ユーザー
  participant D as 設計(ChatGPT Work)
  participant C as 実装(Claude)
  participant G as GitHub/CI
  participant V as 検証(ChatGPT)
  D->>G: ① タスクIssue起票（設計書§・要件ID・受け入れ条件）
  U->>G: 着手承認（label: ready）
  C->>G: ② feature/T-xxx ブランチで実装 ③ 単体テスト追加
  C->>G: ④ Pull Request（テンプレート記入）
  G->>G: CI（Windows）：build/test/lint/trace/E2E/成果物
  V->>G: ⑤ 仕様整合レビュー ⑥ CI結果・成果物の検証（必要ならローカル再実行）
  alt 不合格
    V->>G: ⑦ Bug Issue / 変更要求（再現手順・期待値・実測値・ログ）
    C->>G: ⑧ 修正コミット
    V->>G: ⑨ 再テスト
  end
  V->>G: 合格判定（label: verified）＋ trace/requirements.csv 更新
  U->>G: ⑩ マージ承認 → main へ統合
```

## 3. GitHub の運用（DEV-002）

### 3.1 ブランチ

| ブランチ | 用途 | 保護 |
|---|---|---|
| `main` | 統合済み・常にビルド可能 | 直接push禁止、CI必須、`verified` ラベル必須、ユーザー承認1 |
| `feature/T-xxx-短い名前` | タスク実装 | ― |
| `fix/BUG-番号` | 不具合修正（タスク外） | ― |
| `docs/…` | 設計書改訂 | 設計担当とユーザーのレビュー |
| `release/vX.Y` | 配布用（P9以降） | 同 main |

### 3.2 ラベル

`task` `bug` `design-change` `open-issue` / `P0`〜`P9` / `ready` `in-progress` `needs-review` `changes-requested` `verified` `blocked` / `needs-real-machine`（実機確認が必要） / `area:map` `area:signal` `area:timetable` …

### 3.3 Issue テンプレート

| テンプレート | 必須項目 |
|---|---|
| タスク（task.yml） | タスクID、要件ID、依存タスク、設計書の節、やること、受け入れ条件、完了の定義 |
| 不具合（bug.yml） | 発生タスク/PR、**再現手順**（CLIコマンドまたはE2E手順）、期待値（設計書の節を引用）、実測値、ログ・スクリーンショット、重大度（S1 安全/データ破損、S2 機能不全、S3 軽微） |
| 設計変更（design-change.yml） | 変更理由、影響する要件・タスク、代替案 |
| 実機確認報告（real-machine.yml） | RM-ID、環境（OS版・CPU・GPU・表示倍率）、結果、スクリーンショット |

### 3.4 Pull Request テンプレート

```markdown
## 対応タスク / 要件
- タスク: T-503
- 要件: OPT-001, OPT-002
## 変更内容
## テスト
- 追加したテスト: tc_opt_001_example1, tc_opt_002_example2
- ローカル実行結果: （要約）
## 設計書との差異
- なし / あり（理由・設計変更Issue番号）
## 確認できていないこと
- （実機でしか確認できない項目など）
## チェック
- [ ] cargo fmt / clippy -D warnings / test
- [ ] pnpm lint / test
- [ ] trace check
- [ ] 他タスクの領域を変更していない（した場合は理由）
```

## 4. 検証担当（ChatGPT）のレビュー手順

1. **仕様整合**：PRの差分を、タスクIssueに書かれた設計書の節と照合。式・定数・状態遷移・エラーコードが一致しているか。
2. **テストの妥当性**：受け入れ条件がテストとして実装されているか。テストが常に成功する形（オラクルなし）になっていないか。境界値・異常系があるか。
3. **CI結果**：全ジョブ成功、JUnit の件数が前回から不自然に減っていないか、ベンチの回帰（+20%以上）がないか。
4. **再実行**（可能な環境なら）：`railsim-cli` で期待値JSONと比較、またはCIの成果物（ログ・スクリーンショット）を確認。
5. **判定**：合格 → `verified` ラベルと `trace/requirements.csv` の `status`・`verified_by`・`evidence`（CIの実行URL）を更新するコミットをPRに追加。不合格 → Bug Issue。
6. **安全関連（S1）の不具合**は、他のタスクより優先して修正する。

### 4.1 不具合報告の例

```markdown
### BUG-042 例題1で102が副本線に割り当てられる
- PR: #57（T-503）
- 再現: `railsim-cli adjust fixtures/mini.krw --json > out.json`
- 期待（06章 §8 例題1）: 101 が B 副本線で待避、102 は 1線スルー直線側
- 実測: out.json の proposals[0].changes に `102 B track=1(副本線)`
- ログ: artifacts/test-logs/tc_opt_001.log 12行目
- 重大度: S2
```

## 5. CI 設計（DEV-003）

`.github/workflows/ci.yml`（PRごと）、`nightly.yml`（毎日）、`release.yml`（タグ）。

| ジョブ | ランナー | 内容 | 成果物 |
|---|---|---|---|
| lint | windows-latest | cargo fmt --check、clippy -D warnings、eslint、tsc --noEmit | ― |
| test-rust | windows-latest | cargo test --workspace（JUnit出力：cargo2junit 等） | junit-rust.xml、test-logs/ |
| test-ts | windows-latest | vitest --reporter=junit | junit-ts.xml |
| scenario | windows-latest | `railsim-cli` で fixtures の期待値比較、決定論（2回実行のハッシュ比較） | scenario-report.json |
| trace | ubuntu-latest | `tools/trace check`（要件→タスク→テストの網羅） | trace-report.md |
| build | windows-latest | `tauri build`（NSIS/MSI） | インストーラ（保持7日） |
| e2e | windows-latest | インストールせずビルド済みexeを tauri-driver で起動、WebdriverIO | screenshots/、app-logs/、junit-e2e.xml |
| license | ubuntu-latest | cargo-about / npm ライセンス許可リスト検査 | THIRD_PARTY_LICENSES.txt |
| bench（nightly） | windows-latest | criterion＋CLIベンチ S/M/L | bench.json（前回比較） |
| fuzz（nightly） | ubuntu-latest | cargo fuzz（取込パーサ）30分 | crash/ |
| safety（nightly） | windows-latest | 安全ファジング（TC-DSP-021 の長時間版） | safety-report.json |

**CIの制約**：GitHub ホストランナーはGPUがなく描画性能の評価には使えない（RM-01/02で実機確認）。ネットワークは使わない（地形はモック）。

## 6. 実装状況の追跡（DEV-005）

[trace/requirements.csv](trace/requirements.csv) の `status` 列の値：

| status | 意味 | 誰が更新 |
|---|---|---|
| 未着手 | ― | ― |
| 実装中 | タスクIssueが `in-progress` | Claude |
| 実装済（未検証） | PR作成済、CI成功 | Claude |
| 差戻し | 検証で不合格 | ChatGPT |
| CI検証済 | 検証担当が合格判定（実機不要の要件はこれで合格扱い） | ChatGPT |
| 実機確認待ち | CI検証済だが RM-xx が必要 | ChatGPT |
| 合格 | すべての条件を満たした（11章 §11） | ChatGPT（実機項目はユーザー報告後） |

- `tools/trace report` が CSV から進捗表（カテゴリ別・フェーズ別の合格率）を `docs/status.md` に生成する。
- プロトタイプ完成判定（T-906）は「必須要件の全行が `合格`」をスクリプトで確認する。

## 7. ChatGPT が GUI を操作できない場合の検証手段

| 確認したいこと | 手段 |
|---|---|
| 計算の正しさ | CLI＋期待値JSON、単体テスト |
| 画面に要素が出ているか | E2E の DOM アサーション、スクリーンショット（成果物） |
| Canvas内の描画内容 | `debug_scene_graph()` IPC が返す描画オブジェクト一覧（スジの座標・色・ラベル）をJSONで検証 |
| 操作の流れ | E2E のステップログ＋各ステップのスクリーンショット |
| 性能 | CIベンチ（参考）、実機計測ログ（RM-08） |
| 実機でしか分からないもの | `needs-real-machine` ラベル、RM手順書、ユーザーの報告まで「実機確認待ち」 |

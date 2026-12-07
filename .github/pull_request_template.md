## 概要

<!-- 何を・なぜ変えたか（1〜3行） -->

## 対応するタスク・要件

- タスク：<!-- 例：T-006, FT-006 -->
- 要件：<!-- 例：DAT-001, FDB-001 -->
- 設計書：<!-- 例：docs/design/10_database.md §5 -->

## 確認したこと

- [ ] `cargo fmt` / `cargo clippy -- -D warnings` / `cargo test --workspace` が通る
- [ ] `pnpm -r typecheck` / `pnpm -r test` が通る
- [ ] `python tools/trace/trace_check.py` が通る（新しいコードに `trace: <タスクID>` の印を付けた）
- [ ] 共有 crate を変えた場合、両製品のテストが通る（FSH-005）
- [ ] 保存形式を変えた場合、移行（V{n}）を追加し、旧版のファイルが開ける
- [ ] 外部通信を追加していない（地図タイル以外は禁止）

## 検証担当へのお願い

<!-- 重点的に見てほしい点、手で確かめる手順 -->

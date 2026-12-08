#!/usr/bin/env python3
"""トレーサビリティ検査（T-004、DEV-001〜005）。

要件 → タスク → 実装・テスト のつながりの欠落を見つけ、あれば終了コード 1 で CI を失敗させる。

検査内容：
  1. タスクが参照する要件・依存タスクが存在する
  2. 要件がどのタスクからも参照されていない（取りこぼし）
  3. 進捗表（progress.csv）で「実装済み」「完了」のタスクは、コード中に `trace: <タスクID>` の印がある
  4. コード中の `trace:` の印が、存在しないタスクを指していない
  5. 工程表（schedule.csv）と進捗表のタスクIDが実在する

trace: T-004

使い方：python tools/trace/trace_check.py [--root <リポジトリ>] [--report <出力md>]
標準ライブラリだけで動く（外部通信なし）。
"""
from __future__ import annotations

import argparse
import csv
import re
import sys
from pathlib import Path

DONE = {"実装済み", "完了"}
STATUSES = {"未着手", "実装中", "実装済み", "完了", "後回し", "対象外"}
TRACE_RE = re.compile(r"trace:\s*((?:(?:FT|T)-\d{3}[,\s]*)+)")
ID_RE = re.compile(r"(?:FT|T)-\d{3}")
CODE_GLOBS = (
    "crates/**/*.rs", "apps/**/*.rs", "apps/**/*.ts", "apps/**/*.tsx", "apps/**/*.mjs",
    "packages/**/*.ts", "packages/**/*.tsx", "tools/**/*.py", ".github/**/*.yml",
)
# パスの「フォルダ名」として一致したときだけ除外する（ファイル名の一部に含まれても除外しない）
SKIP_DIRS = {"node_modules", "target", "dist", "gen", ".git"}


def read_csv(p: Path) -> list[dict[str, str]]:
    if not p.exists():
        return []
    with p.open(encoding="utf-8-sig", newline="") as f:
        return list(csv.DictReader(f))



def _utf8_console() -> None:
    # Windows の CI（cp1252）や日本語版 Windows（cp932）でも日本語を出力できるようにする
    for s in (sys.stdout, sys.stderr):
        try:
            s.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
        except (AttributeError, ValueError):
            pass

def main() -> int:
    _utf8_console()
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=Path(__file__).resolve().parents[2], type=Path)
    ap.add_argument("--report", type=Path)
    a = ap.parse_args()
    root: Path = a.root

    reqs: dict[str, dict[str, str]] = {}
    tasks: dict[str, dict[str, str]] = {}
    for d in ("docs/design/trace", "docs/freight_design/trace"):
        for r in read_csv(root / d / "requirements.csv"):
            reqs[r["req_id"]] = r
        for t in read_csv(root / d / "tasks.csv"):
            tasks[t["task_id"]] = t
    if not tasks:
        print("エラー: docs/*/trace/tasks.csv が見つかりません", file=sys.stderr)
        return 2

    progress = {r["task_id"]: r for r in read_csv(root / "docs/freight_design/trace/progress.csv")}
    schedule = read_csv(root / "docs/freight_design/trace/schedule.csv")

    errors: list[str] = []
    warns: list[str] = []

    # 1. タスクの参照先
    referenced: set[str] = set()
    for tid, t in tasks.items():
        for rq in t.get("requirements", "").split():
            referenced.add(rq)
            if rq not in reqs:
                errors.append(f"{tid}: 存在しない要件 {rq} を参照")
        for dep in t.get("depends_on", "").split():
            if dep not in tasks:
                errors.append(f"{tid}: 存在しない依存タスク {dep}")

    # 2. 取りこぼし（参照のない要件）は CI を失敗させる
    for rid in sorted(reqs):
        if rid not in referenced and not reqs[rid].get("tasks", "").strip():
            errors.append(f"{rid}: どのタスクにも割り当てられていない要件")

    # 3・4. コード中の印
    marks: dict[str, list[str]] = {}
    for g in CODE_GLOBS:
        for f in root.glob(g):
            if any(part in SKIP_DIRS for part in f.relative_to(root).parts[:-1]):
                continue
            try:
                text = f.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            for m in TRACE_RE.finditer(text):
                for tid in ID_RE.findall(m.group(1)):
                    marks.setdefault(tid, []).append(str(f.relative_to(root)).replace("\\", "/"))
    for tid, files in sorted(marks.items()):
        if tid not in tasks:
            errors.append(f"コードの印 trace: {tid} が存在しないタスクを指しています（{files[0]}）")

    for tid, p in sorted(progress.items()):
        st = p.get("status", "")
        if tid not in tasks:
            errors.append(f"progress.csv: 存在しないタスク {tid}")
            continue
        if st not in STATUSES:
            errors.append(f"progress.csv: {tid} の状態「{st}」は不正（{'/'.join(sorted(STATUSES))}）")
        if st in DONE and tid not in marks:
            errors.append(f"{tid}: 「{st}」だがコードに trace: {tid} の印がない")

    # 5. 工程表
    for row in schedule:
        tid = row.get("task_id", "")
        if tid and tid not in tasks:
            errors.append(f"schedule.csv: 存在しないタスク {tid}")

    done = sum(1 for p in progress.values() if p.get("status") in DONE)
    lines = [
        "# トレーサビリティ検査",
        "",
        f"- 要件 {len(reqs)} 件、タスク {len(tasks)} 件、コードの印があるタスク {len(marks)} 件",
        f"- 進捗表：{len(progress)} 件（実装済み・完了 {done} 件）",
        f"- エラー {len(errors)} 件、警告 {len(warns)} 件",
        "",
    ]
    if errors:
        lines += ["## エラー", ""] + [f"- {e}" for e in errors] + [""]
    if warns:
        lines += ["## 警告", ""] + [f"- {w}" for w in warns[:200]] + [""]
    out = "\n".join(lines)
    print(out)
    if a.report:
        a.report.parent.mkdir(parents=True, exist_ok=True)
        a.report.write_text(out, encoding="utf-8")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())

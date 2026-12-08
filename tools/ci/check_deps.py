#!/usr/bin/env python3
"""crate の依存の向きを検査する。

- F02 §3：共有 → 製品の一方向（共有 crate が freight-* などに依存したら失敗）
- NFR-005（02章）：計算側の crate は tauri・web-sys に依存しない（依存してよいのは apps/*/src-tauri だけ）

`cargo metadata` の結果を読む。
trace: T-001, FT-001
標準ライブラリだけで動く。
"""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import PurePath



def _utf8_console() -> None:
    # Windows の CI（cp1252）や日本語版 Windows（cp932）でも日本語を出力できるようにする
    for s in (sys.stdout, sys.stderr):
        try:
            s.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
        except (AttributeError, ValueError):
            pass

def main() -> int:
    _utf8_console()
    meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--no-deps"]))
    pkgs = {p["name"]: p for p in meta["packages"]}
    root = PurePath(meta["workspace_root"].replace("\\", "/"))

    def rel_parts(p: dict) -> tuple:
        # ワークスペースのルートからの相対パスで判定する（上位フォルダ名に左右されない）
        return PurePath(p["manifest_path"].replace("\\", "/")).relative_to(root).parts

    def area(p: dict) -> str:
        parts = rel_parts(p)
        if "shared" in parts:
            return "shared"
        if "freight" in parts:
            return "freight"
        if "passenger" in parts or "sozo-tetsuro" in parts:
            return "passenger"
        return "other"
    errors = []
    for name, p in pkgs.items():
        a = area(p)
        for d in p["dependencies"]:
            dn = d["name"]
            if dn not in pkgs:
                continue
            b = area(pkgs[dn])
            if a == "shared" and b != "shared":
                errors.append(f"共有 crate {name} が {b} の {dn} に依存しています")
            if {a, b} == {"freight", "passenger"}:
                errors.append(f"製品をまたぐ依存：{name}（{a}）→ {dn}（{b}）")
        is_app = "src-tauri" in rel_parts(p)
        for d in p["dependencies"]:
            dn = d["name"]
            if not is_app and (dn == "tauri" or dn.startswith("tauri-") or dn == "web-sys"):
                errors.append(f"計算側の crate {name} が {dn} に依存しています（NFR-005）")
    for e in errors:
        print("エラー:", e)
    print(f"依存の向きの検査：{len(pkgs)} crate、エラー {len(errors)} 件")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())

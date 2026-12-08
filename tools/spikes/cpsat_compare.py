#!/usr/bin/env python3
"""T-012 後半：OR-Tools CP-SAT で、rail-opt の例題（JSON に書き出したもの）を解いて時間を測る。

前提：`pip install ortools`。モデルは次で書き出す（時間・係数はすべて整数なので CP-SAT に正確に移せる）。
  SPIKE_EXPORT_DIR=target/spike cargo run -p rail-opt --release --example solver_spike
使い方：
  python tools/spikes/cpsat_compare.py target/spike --time-limit 30 --workers 1
出力は Markdown の表（HiGHS の表と並べて docs/spikes/T-012_solver_spike.md に貼る）。
"""
from __future__ import annotations

import argparse
import sys
import json
import math
import time
from pathlib import Path

from ortools.sat.python import cp_model

BIG = 10_000_000  # 無限大の代わり（例題の時間は 4 時間＝14,400 秒以内）


def to_int(x, default: int | None = None) -> int:
    # JSON では ±無限大が null になる。上限なら +BIG、下限なら -BIG として扱う
    if x is None:
        if default is None:
            raise ValueError("係数が null です")
        return default
    if not math.isfinite(x):
        return BIG if x > 0 else -BIG
    r = round(x)
    if abs(r - x) > 1e-9:
        raise ValueError(f"整数でない係数・上下限: {x}")
    return int(r)


def solve(model_json: dict, time_limit: float, workers: int, seed: int) -> dict:
    m = cp_model.CpModel()
    xs = []
    for v in model_json["vars"]:
        lb, ub = to_int(v["lb"], -BIG), to_int(v["ub"], BIG)
        if v["kind"] == "Binary":
            xs.append(m.NewBoolVar(v["name"]))
        else:
            # 例題の連続変数（時刻・遅れ）は秒単位の整数値で最適解が取れる
            xs.append(m.NewIntVar(lb, ub, v["name"]))
    for r in model_json["rows"]:
        expr = sum(to_int(c) * xs[i] for i, c in r["terms"])
        lb, ub = to_int(r["lb"], -BIG), to_int(r["ub"], BIG)
        if lb > -BIG:
            m.Add(expr >= lb)
        if ub < BIG:
            m.Add(expr <= ub)
    obj = sum(to_int(v["obj"]) * xs[i] for i, v in enumerate(model_json["vars"]) if v["obj"] != 0)
    if model_json["sense"] == "Minimize":
        m.Minimize(obj)
    else:
        m.Maximize(obj)
    s = cp_model.CpSolver()
    s.parameters.max_time_in_seconds = time_limit
    s.parameters.num_workers = workers
    s.parameters.random_seed = seed
    t0 = time.perf_counter()
    st = s.Solve(m)
    dt = time.perf_counter() - t0
    name = {cp_model.OPTIMAL: "最適", cp_model.FEASIBLE: "実行可能解（時間切れ）",
            cp_model.INFEASIBLE: "実行不能", cp_model.UNKNOWN: "解なし（時間切れ）"}.get(st, str(st))
    obj_v = s.ObjectiveValue() if st in (cp_model.OPTIMAL, cp_model.FEASIBLE) else None
    return {"status": name, "objective": obj_v, "bound": s.BestObjectiveBound(), "seconds": dt}



def _utf8_console() -> None:
    # Windows の CI（cp1252）や日本語版 Windows（cp932）でも日本語を出力できるようにする
    for s in (sys.stdout, sys.stderr):
        try:
            s.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
        except (AttributeError, ValueError):
            pass

def main() -> None:
    _utf8_console()
    ap = argparse.ArgumentParser()
    ap.add_argument("dir", type=Path)
    ap.add_argument("--time-limit", type=float, default=30.0)
    ap.add_argument("--workers", type=int, default=1)
    ap.add_argument("--seed", type=int, default=0)
    a = ap.parse_args()
    files = sorted(a.dir.glob("single_track_*.json"), key=lambda p: (len(p.name), p.name))
    print(f"| 区間 | 列車（上下計） | 結果 | 目的値（遅れ秒） | 下界 | 時間（{a.workers}スレッド） |")
    print("|---:|---:|---|---:|---:|---:|")
    for f in files:
        mj = json.loads(f.read_text(encoding="utf-8"))
        stem = f.stem.split("_")  # single_track_s3_n6
        s_, n_ = stem[2][1:], stem[3][1:]
        r = solve(mj, a.time_limit, a.workers, a.seed)
        o = "-" if r["objective"] is None else f"{r['objective']:.0f}"
        print(f"| {s_} | {n_} | {r['status']} | {o} | {r['bound']:.0f} | {r['seconds']:.2f}s |", flush=True)


if __name__ == "__main__":
    main()

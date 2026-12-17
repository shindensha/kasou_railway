"""s30：面積の閾値と重複の除去（F03 §2.3、FSEC-003、FT-102）。

- 面積が閾値（既定 1,000 m²）未満の輪郭は除く（小規模の作業所・個人事業者に関わる情報を扱わない）
- 同じ形（重なりが 95% 以上で、面積の差が 5% 以内）の輪郭は1つにする（ID の小さいほうを残す）
- 親が除かれた輪郭は、残った祖先を親にする
"""

from __future__ import annotations

from pathlib import Path

from shapely.strtree import STRtree

from .common import geodesic_area, geom_from_json, read_jsonl, write_jsonl

MIN_AREA_M2 = 1000.0
DUP_RATIO = 0.95


def sort_key(oid: str) -> tuple[str, int]:
    return (oid[0], int(oid[1:]))


def filter_rows(in_dir: Path, out_dir: Path, min_area_m2: float = MIN_AREA_M2) -> dict[str, int]:
    rows = list(read_jsonl(in_dir / "s20_underlay.jsonl"))
    small = {r["id"] for r in rows if r["area_m2"] < min_area_m2}
    keep = [r for r in rows if r["id"] not in small]
    keep.sort(key=lambda r: sort_key(r["id"]))
    geoms = [geom_from_json(r["geometry"]) for r in keep]
    tree = STRtree(geoms)
    dup: set[str] = set()
    for i, r in enumerate(keep):
        if r["id"] in dup:
            continue
        for j in tree.query(geoms[i]):
            j = int(j)
            if j <= i or keep[j]["id"] in dup:
                continue
            a, b = r["area_m2"], keep[j]["area_m2"]
            if abs(a - b) > 0.05 * max(a, b):
                continue
            inter = geodesic_area(geoms[i].intersection(geoms[j]))
            if inter >= DUP_RATIO * max(a, b):
                dup.add(keep[j]["id"])
    removed = small | dup
    parent_of = {r["id"]: r.get("parent") for r in rows}
    out = []
    for r in keep:
        if r["id"] in dup:
            continue
        p = r.get("parent")
        while p is not None and p in removed:
            p = parent_of.get(p)
        out.append({**r, "parent": p})
    n = write_jsonl(out_dir / "s30_underlay.jsonl", out)
    return {"s30_underlay": n, "s30_small": len(small), "s30_duplicate": len(dup)}

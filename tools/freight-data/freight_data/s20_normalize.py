"""s20：多角形の修復・測地線面積・入れ子の親子付け（F03 §2.3、FT-102）。

- 自己交差などは shapely の make_valid で直し、面の部分だけを残す（直せないものは除く）
- 面積は GRS80 楕円体上の測地線面積 [m²]
- 入れ子：ある輪郭の 95% 以上が別の（より大きい）輪郭の中にあれば、最も小さいその輪郭を親にする。
  外側の敷地と内側の区画は両方とも残す
"""

from __future__ import annotations

from pathlib import Path

from shapely import make_valid
from shapely.geometry import MultiPolygon, Polygon
from shapely.geometry.base import BaseGeometry
from shapely.strtree import STRtree

from .common import geodesic_area, geodesic_perimeter, geom_from_json, geom_to_json, read_jsonl, write_jsonl

NEST_RATIO = 0.95


def polygonal(g: BaseGeometry) -> BaseGeometry | None:
    """面の部分だけ（Polygon / MultiPolygon）。なければ None。"""
    if isinstance(g, (Polygon, MultiPolygon)):
        return g if not g.is_empty else None
    parts = [p for p in getattr(g, "geoms", []) if isinstance(p, (Polygon, MultiPolygon))]
    polys: list[Polygon] = []
    for p in parts:
        polys.extend(p.geoms if isinstance(p, MultiPolygon) else [p])
    if not polys:
        return None
    return polys[0] if len(polys) == 1 else MultiPolygon(polys)


def normalize(in_dir: Path, out_dir: Path) -> dict[str, int]:
    rows = []
    repaired = 0
    dropped = 0
    for r in read_jsonl(in_dir / "s10_underlay.jsonl"):
        g = geom_from_json(r["geometry"])
        fixed = False
        if not g.is_valid:
            g = polygonal(make_valid(g))
            fixed = True
            repaired += 1
            if g is None:
                dropped += 1
                continue
        area = geodesic_area(g)
        if area <= 0:
            dropped += 1
            continue
        rows.append(
            {
                **r,
                "geometry": geom_to_json(g),
                "area_m2": area,
                "perimeter_m": geodesic_perimeter(g),
                "repaired": fixed,
            }
        )
    # 親子付け
    geoms = [geom_from_json(r["geometry"]) for r in rows]
    tree = STRtree(geoms)
    for i, r in enumerate(rows):
        gi = geoms[i]
        best = None
        for j in tree.query(gi):
            j = int(j)
            if j == i or rows[j]["area_m2"] <= r["area_m2"]:
                continue
            inter = gi.intersection(geoms[j])
            if inter.is_empty:
                continue
            if geodesic_area(inter) >= NEST_RATIO * r["area_m2"]:
                if best is None or (rows[j]["area_m2"], rows[j]["id"]) < (rows[best]["area_m2"], rows[best]["id"]):
                    best = j
        r["parent"] = rows[best]["id"] if best is not None else None
    n = write_jsonl(out_dir / "s20_underlay.jsonl", rows)
    return {"s20_underlay": n, "s20_repaired": repaired, "s20_dropped": dropped}

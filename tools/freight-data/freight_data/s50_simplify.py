"""s50：表示用の簡略化と表示を始める拡大率（F03 §2.3、FT-102）。

- 輪郭の重心を中心とする正距方位図法に写し、Douglas–Peucker（許容誤差 2 m、形を壊さない）で簡略化して戻す
- 採用時の面積は簡略化前の値（area_m2）。簡略化後の面積（area_display_m2）との差を記録する
- 表示を始める拡大率：面積で決め、入れ子の子は親より 1 段以上寄った表示から
"""

from __future__ import annotations

from pathlib import Path

import numpy as np
from pyproj import Transformer
from shapely import transform as _transform

from .common import geodesic_area, geom_from_json, geom_to_json, read_jsonl, write_jsonl

TOLERANCE_M = 2.0


def min_zoom_for(area_m2: float) -> int:
    if area_m2 >= 1_000_000:
        return 11
    if area_m2 >= 100_000:
        return 12
    if area_m2 >= 10_000:
        return 13
    return 14


def simplify_geom(g, tolerance_m: float = TOLERANCE_M):
    c = g.centroid
    proj = f"+proj=aeqd +lat_0={c.y:.7f} +lon_0={c.x:.7f} +ellps=GRS80 +units=m +no_defs"
    fwd = Transformer.from_crs("EPSG:4326", proj, always_xy=True)
    inv = Transformer.from_crs(proj, "EPSG:4326", always_xy=True)
    def fw(xy):
        x, y = fwd.transform(xy[:, 0], xy[:, 1])
        return np.column_stack([x, y])

    def bw(xy):
        x, y = inv.transform(xy[:, 0], xy[:, 1])
        return np.column_stack([x, y])

    m = _transform(g, fw)
    s = m.simplify(tolerance_m, preserve_topology=True)
    return _transform(s, bw)


def simplify(in_dir: Path, out_dir: Path) -> dict[str, int]:
    rows = list(read_jsonl(in_dir / "s40_underlay.jsonl"))
    by_id = {r["id"]: r for r in rows}
    over = 0
    for r in rows:
        g = geom_from_json(r["geometry"])
        s = simplify_geom(g)
        if s.is_empty or not s.is_valid:
            s = g
        r["geometry"] = geom_to_json(s)
        r["area_display_m2"] = geodesic_area(geom_from_json(r["geometry"]))
        diff = abs(r["area_display_m2"] - r["area_m2"]) / r["area_m2"]
        r["simplify_diff"] = diff
        over += 1 if diff > 0.02 else 0
        r["min_zoom"] = min_zoom_for(r["area_m2"])
    # 子は親より寄った表示から（親の連鎖に沿って）
    def depth_zoom(r: dict, seen: set[str]) -> int:
        p = r.get("parent")
        if p is None or p not in by_id or p in seen:
            return r["min_zoom"]
        return max(r["min_zoom"], depth_zoom(by_id[p], seen | {r["id"]}) + 1)

    for r in rows:
        r["min_zoom"] = min(16, depth_zoom(r, set()))
    n = write_jsonl(out_dir / "s50_underlay.jsonl", rows)
    return {"s50_underlay": n, "s50_simplify_over_2pct": over}

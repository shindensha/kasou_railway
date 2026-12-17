"""段に共通の道具：決定的な JSON Lines、測地線面積、日本の範囲。"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any, Iterable, Iterator

from pyproj import Geod
from shapely.geometry import mapping, shape
from shapely.geometry.base import BaseGeometry

GEOD = Geod(ellps="GRS80")

# 日本の範囲（経度・緯度）。工場配置エディタの範囲（E-IND-503）と同じ
JAPAN = (122.0, 20.0, 154.0, 46.0)

# 座標の丸め（7桁 ≒ 1 cm。出力を決定的にする）
COORD_DIGITS = 7


def in_japan(lon: float, lat: float) -> bool:
    return JAPAN[0] <= lon <= JAPAN[2] and JAPAN[1] <= lat <= JAPAN[3]


def geodesic_area(g: BaseGeometry) -> float:
    """GRS80 楕円体上の面積 [m²]（向きによらず正）。"""
    if g.is_empty:
        return 0.0
    a, _ = GEOD.geometry_area_perimeter(g)
    return abs(a)


def geodesic_perimeter(g: BaseGeometry) -> float:
    if g.is_empty:
        return 0.0
    _, p = GEOD.geometry_area_perimeter(g)
    return p


def round_coords(obj: Any) -> Any:
    if isinstance(obj, float):
        return round(obj, COORD_DIGITS)
    if isinstance(obj, (list, tuple)):
        return [round_coords(x) for x in obj]
    return obj


def geom_to_json(g: BaseGeometry) -> dict:
    m = mapping(g)
    return {"type": m["type"], "coordinates": round_coords(m["coordinates"])}


def geom_from_json(d: dict) -> BaseGeometry:
    return shape(d)


def dumps(obj: Any) -> str:
    return json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def write_jsonl(path: Path, rows: Iterable[dict], key: str = "id") -> int:
    rows = sorted(rows, key=lambda r: r[key])
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="\n") as f:
        for r in rows:
            f.write(dumps(r) + "\n")
    return len(rows)


def read_jsonl(path: Path) -> Iterator[dict]:
    with path.open(encoding="utf-8") as f:
        for line in f:
            if line.strip():
                yield json.loads(line)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

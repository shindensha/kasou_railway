"""s10：OSM から下絵候補と港域の輪郭を抽出する（F03 §2.2、FT-101）。

閉じたウェイとマルチポリゴンのリレーションを面にし、F03 §2.2 のタグに当たるものだけを残す。
名称（name・name:ja・operator）はここでは残し、s40 で種類候補を作ったあと捨てる。
"""

from __future__ import annotations

import json
from pathlib import Path

import osmium
from shapely.geometry import Polygon, shape

from .common import geom_to_json, write_jsonl

KEYS = ("landuse", "industrial", "man_made", "building", "power", "harbour")
# 種類候補に使うタグ
HINT_TAGS = ("product", "industrial", "landuse", "man_made", "building", "power", "plant:source", "craft")
NAME_TAGS = ("name", "name:ja", "operator", "brand", "official_name", "short_name")


def category(tags: dict[str, str]) -> str | None:
    """下絵の種別（F03 §2.2）。港域は 'port'。当たらなければ None。"""
    g = tags.get
    if g("landuse") == "port" or g("industrial") == "port" or g("harbour") not in (None, "no"):
        return "port"
    if g("landuse") == "quarry" or g("industrial") == "mine":
        return "quarry"
    if g("power") == "plant":
        return "power"
    if g("industrial") in ("oil", "fuel"):
        return "oil"
    if g("building") == "warehouse" or g("industrial") == "warehouse":
        return "warehouse"
    if (
        g("landuse") == "industrial"
        or g("man_made") == "works"
        or g("building") in ("industrial", "factory")
        or g("industrial") not in (None, "no")
    ):
        return "industrial"
    return None


def extract(pbf: Path, out_dir: Path) -> dict[str, int]:
    """`pbf`（.osm.pbf / .osm）から抽出し、s10_underlay.jsonl・s10_port_areas.jsonl を書く。"""
    factory = osmium.geom.GeoJSONFactory()
    under: list[dict] = []
    ports: list[dict] = []
    # 面にできなかった閉じたウェイ（自己交差など）は、頂点の列から多角形にして s20 で直す
    closed: dict[int, tuple[dict[str, str], list[tuple[float, float]]]] = {}
    made: set[int] = set()

    def emit(oid: str, tags: dict[str, str], g) -> None:
        cat = category(tags)
        if cat is None:
            return
        row = {
            "id": oid,
            "category": cat,
            "tags": {k: tags[k] for k in HINT_TAGS if k in tags},
            "names": [tags[k] for k in NAME_TAGS if k in tags],
            "geometry": geom_to_json(g),
        }
        (ports if cat == "port" else under).append(row)

    fp = osmium.FileProcessor(str(pbf)).with_areas(osmium.filter.KeyFilter(*KEYS))
    for o in fp:
        if o.is_way():
            tags = {t.k: t.v for t in o.tags}
            if category(tags) is not None and len(o.nodes) >= 4 and o.nodes[0].ref == o.nodes[-1].ref:
                try:
                    closed[o.id] = (tags, [(n.lon, n.lat) for n in o.nodes])
                except osmium.InvalidLocationError:
                    pass
            continue
        if not o.is_area():
            continue
        tags = {t.k: t.v for t in o.tags}
        if category(tags) is None:
            continue
        try:
            g = shape(json.loads(factory.create_multipolygon(o)))
        except (RuntimeError, ValueError):
            continue
        if o.from_way():
            made.add(o.orig_id())
            closed.pop(o.orig_id(), None)
        emit(("w" if o.from_way() else "r") + str(o.orig_id()), tags, g)
    for wid, (tags, coords) in closed.items():
        if wid not in made:
            emit("w" + str(wid), tags, Polygon(coords))
    return {
        "s10_underlay": write_jsonl(out_dir / "s10_underlay.jsonl", under),
        "s10_port_areas": write_jsonl(out_dir / "s10_port_areas.jsonl", ports),
    }

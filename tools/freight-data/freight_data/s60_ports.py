"""s60：港データ（国土数値情報「港湾」）の整形と、OSM の港域の割り当て（F18 §2、FT-106）。

- 入力：国土数値情報 C02 の GML（JPGIS 2.1、座標は (緯度, 経度)）。属性は製品仕様書 第3.2版の
  type2（11 国際戦略港湾・12 国際拠点港湾・13 重要港湾・14 地方港湾・15 56条港湾・99 その他）、
  portCode、portName、mooringFacilitiesLength など
- 収録：国際戦略・国際拠点・重要・地方港湾（地方港湾は既定で無効、FOI-24）。56条港湾・その他は収録しない
- 種別の最新化：`ports_overrides.toml` で港湾コードごとに種別を上書きする（指定の変更の反映）
- 港域：OSM の港域の輪郭（landuse=port など）を、5 km 以内で最も近い港に割り当てて合わせる。
  なければアプリが半径 1.5 km の円を使う
- 港名は公共施設の名称なので残す（企業名・ふ頭名は扱わない）
"""

from __future__ import annotations

import json
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path

from shapely import make_valid
from shapely.geometry import Point
from shapely.ops import unary_union

from .common import GEOD, geodesic_area, geom_from_json, geom_to_json, in_japan, read_jsonl, write_jsonl
from .s20_normalize import polygonal
from .s50_simplify import simplify_geom

KIND_BY_TYPE2 = {"11": "strategic", "12": "hub", "13": "major", "14": "local"}
KIND_LABEL = {"strategic": "国際戦略港湾", "hub": "国際拠点港湾", "major": "重要港湾", "local": "地方港湾"}
AREA_RADIUS_M = 5000.0


def _local(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def _href(el: ET.Element) -> str | None:
    for k, v in el.attrib.items():
        if _local(k) == "href":
            return v.lstrip("#")
    return None


def _pos(el: ET.Element) -> tuple[float, float] | None:
    """gml:Point から (経度, 緯度)。gml:pos は「緯度 経度」の順。"""
    for c in el.iter():
        if _local(c.tag) in ("pos", "coordinates") and c.text:
            v = c.text.replace(",", " ").split()
            if len(v) >= 2:
                lat, lon = float(v[0]), float(v[1])
                return (lon, lat)
    return None


def parse_c02_gml(path: Path) -> list[dict]:
    root = ET.parse(path).getroot()
    points: dict[str, tuple[float, float]] = {}
    for el in root.iter():
        if _local(el.tag) == "Point":
            pid = next((v for k, v in el.attrib.items() if _local(k) == "id"), None)
            p = _pos(el)
            if pid and p:
                points[pid] = p
    out = []
    for el in root.iter():
        if _local(el.tag) not in ("PortAndHarbor", "Port"):
            continue
        f: dict[str, object] = {}
        for c in el:
            name = _local(c.tag)
            if name == "position":
                h = _href(c)
                f["lonlat"] = points.get(h) if h else _pos(c)
            elif c.text is not None and c.text.strip():
                f[name] = c.text.strip()
        out.append(f)
    return out


def parse_geojson(path: Path) -> list[dict]:
    d = json.loads(path.read_text(encoding="utf-8"))
    out = []
    for ft in d.get("features", []):
        g = ft.get("geometry") or {}
        props = dict(ft.get("properties") or {})
        if g.get("type") == "Point":
            props["lonlat"] = tuple(g["coordinates"][:2])
        out.append(props)
    return out


def load_overrides(path: Path | None) -> dict[str, str]:
    if path is None or not path.exists():
        return {}
    d = tomllib.loads(path.read_text(encoding="utf-8"))
    out = {}
    for p in d.get("port", []):
        if p.get("kind") not in KIND_LABEL:
            raise ValueError(f"ports_overrides の種別が正しくありません：{p}")
        out[str(p["code"])] = p["kind"]
    return out


def display_name(n: str) -> str:
    n = n.strip()
    return n if n.endswith("港") else n + "港"


def _distance_m(lonlat: tuple[float, float], g) -> float:
    """点から多角形までのおおよその距離 [m]（中では 0）。"""
    p = Point(lonlat)
    if g.contains(p):
        return 0.0
    from shapely.ops import nearest_points

    q = nearest_points(g, p)[0]
    _, _, d = GEOD.inv(lonlat[0], lonlat[1], q.x, q.y)
    return d


def ports(src: Path, in_dir: Path, out_dir: Path, overrides: Path | None = None) -> dict[str, int]:
    feats = parse_geojson(src) if src.suffix.lower() in (".json", ".geojson") else parse_c02_gml(src)
    ov = load_overrides(overrides)
    rows = []
    skipped = 0
    outside = 0
    for f in feats:
        code = str(f.get("portCode", "")).strip()
        kind = ov.get(code) or KIND_BY_TYPE2.get(str(f.get("type2", "")).strip())
        ll = f.get("lonlat")
        if not code or kind is None or not ll:
            skipped += 1
            continue
        lon, lat = float(ll[0]), float(ll[1])  # type: ignore[index]
        if not in_japan(lon, lat):
            outside += 1
        try:
            mooring = round(float(str(f.get("mooringFacilitiesLength", "0"))))
        except ValueError:
            mooring = 0
        rows.append(
            {
                "id": code,
                "name": display_name(str(f.get("portName", code))),
                "kind": kind,
                "enabled": kind != "local",
                "lon": round(lon, 7),
                "lat": round(lat, 7),
                "mooring_m": mooring,
                "area": None,
                "area_m2": 0.0,
            }
        )
    # 同じ港湾コードは1つに（最初のもの）
    uniq: dict[str, dict] = {}
    for r in rows:
        uniq.setdefault(r["id"], r)
    rows = list(uniq.values())
    # 港域の割り当て
    areas = in_dir / "s10_port_areas.jsonl"
    assigned: dict[str, list] = {}
    if areas.exists() and rows:
        for a in read_jsonl(areas):
            g = geom_from_json(a["geometry"])
            if not g.is_valid:
                g = polygonal(make_valid(g))
                if g is None or g.is_empty:
                    continue
            best = None
            for r in rows:
                d = _distance_m((r["lon"], r["lat"]), g)
                if d <= AREA_RADIUS_M and (best is None or (d, r["id"]) < best[0]):
                    best = ((d, r["id"]), r["id"])
            if best is not None:
                assigned.setdefault(best[1], []).append(g)
    for r in rows:
        gs = assigned.get(r["id"])
        if gs:
            u = unary_union(gs)
            if not u.is_valid:
                u = polygonal(make_valid(u)) or u
            g = simplify_geom(u, 5.0)
            if g.is_empty or not g.is_valid:
                g = u
            r["area"] = geom_to_json(g)
            r["area_m2"] = geodesic_area(geom_from_json(r["area"]))
    n = write_jsonl(out_dir / "s60_ports.jsonl", rows)
    counts = {f"s60_ports_{k}": sum(1 for r in rows if r["kind"] == k) for k in KIND_LABEL}
    return {"s60_ports": n, "s60_skipped": skipped, "s60_outside_japan": outside,
            "s60_with_area": sum(1 for r in rows if r["area"]), **counts}

"""全段を合成データで通す（AC-F12-1・AC-F12-2、FT-101〜106）。"""

from __future__ import annotations

import json
import math
import sqlite3
from pathlib import Path

import pytest
from shapely.geometry import shape

from freight_data import quality as q
from freight_data.cli import build
from freight_data.common import geodesic_area, read_jsonl
from freight_data.s40_hints import hints_for, load_dict

from freight_data.synthetic import NAMES

HERE = Path(__file__).resolve().parent.parent


def sources(tmp: Path) -> Path:
    s = (HERE / "sources.toml").read_text(encoding="utf-8")
    s = s.replace('file = "japan-latest.osm.pbf"', 'file = "japan-latest.osm.pbf.osm"')
    p = tmp / "sources.toml"
    p.write_text(s, encoding="utf-8")
    return p


def run(snapshot_dir: Path, tmp: Path, out: str = "build") -> Path:
    return build(
        "test",
        snapshot_dir,
        tmp / out,
        sources_toml=sources(tmp),
        dict_path=HERE / "dict" / "keywords.tsv",
        overrides=HERE / "ports_overrides.toml",
        commit="test",
    )


def rows(db: Path) -> dict[str, dict]:
    con = sqlite3.connect(db)
    con.row_factory = sqlite3.Row
    out = {r["source_ref"]: dict(r) for r in con.execute("SELECT * FROM underlay")}
    con.close()
    return out


def test_build_is_reproducible(snapshot_dir: Path, tmp_path: Path) -> None:
    """FT-101・AC-F12-1：同じ入力から同じ中間データと同じ underlay.sqlite（バイト一致）"""
    a = run(snapshot_dir, tmp_path, "a")
    b = run(snapshot_dir, tmp_path, "b")
    for f in ["underlay.sqlite", "manifest.json", "ATTRIBUTION.md", "ODbL_NOTICE.txt"]:
        assert (a / f).read_bytes() == (b / f).read_bytes(), f
    for f in sorted((a / "work").iterdir()):
        assert f.read_bytes() == (b / "work" / f.name).read_bytes(), f.name
    m = json.loads((a / "manifest.json").read_text(encoding="utf-8"))
    assert set(m["inputs_sha256"]) == {"osm", "ports"}
    assert m["counts"]["s10_underlay"] == 14  # 対象の14件（港域・住宅地を除く）
    assert m["tool_commit"] == "test"


def test_normalize_area_nesting_filter(snapshot_dir: Path, tmp_path: Path) -> None:
    """FT-102：面積（GIS の計算と ±1%）、穴、入れ子、閾値・重複・修復、簡略化の差 ±2%"""
    out = run(snapshot_dir, tmp_path)
    r = rows(out / "underlay.sqlite")
    # 矩形は局所の正距方位図法の m で作ったので、面積は 幅×高さ と ±1% で一致する
    for ref, area in [("w1001", 600_000), ("w1002", 20_000), ("w1010", 200_000), ("w1013", 50_000)]:
        assert abs(r[ref]["area_m2"] / area - 1) < 0.01, (ref, r[ref]["area_m2"])
    # 穴のあるマルチポリゴン：400×400 − 100×100
    assert abs(r["r1"]["area_m2"] / 150_000 - 1) < 0.01
    # 入れ子：製鋼工場の親は製鉄所の敷地、表示はより寄ってから
    assert r["w1002"]["parent"] == r["w1001"]["id"]
    assert r["w1001"]["parent"] is None
    assert r["w1002"]["min_zoom"] > r["w1001"]["min_zoom"]
    # 小さすぎる輪郭・重複・港域・対象外は残らない
    assert "w1006" not in r and "w1016" not in r and "w1017" not in r
    assert ("w1007" in r) != ("w1008" in r)
    # 自己交差は直して残す（面積は 2 つの三角形）
    assert "w1009" in r and shape(json.loads(r["w1009"]["geom"])).is_valid
    assert abs(r["w1009"]["area_m2"] / 20_000 - 1) < 0.02
    for x in r.values():
        assert abs(x["area_display_m2"] - x["area_m2"]) / x["area_m2"] <= 0.02
    assert {x["category"] for x in r.values()} == {"industrial", "warehouse", "quarry", "power", "oil"}


def test_geodesic_area_matches_ellipsoid_formula() -> None:
    """FT-102：経緯度の四角形の楕円体の面積（解析式）と ±0.1%"""
    lon0, lat0, d = 139.0, 35.0, 0.01
    g = shape({"type": "Polygon", "coordinates": [[[lon0, lat0], [lon0 + d, lat0], [lon0 + d, lat0 + d], [lon0, lat0 + d], [lon0, lat0]]]})
    a = 6378137.0
    f = 1 / 298.257222101
    e = math.sqrt(f * (2 - f))

    def q_(phi: float) -> float:
        s = math.sin(phi)
        return (1 - e * e) * (s / (1 - e * e * s * s) + math.log((1 + e * s) / (1 - e * s)) / (2 * e))

    exact = a * a / 2 * math.radians(d) * (q_(math.radians(lat0 + d)) - q_(math.radians(lat0)))
    assert abs(geodesic_area(g) / exact - 1) < 0.001


BOUNDARY = [
    # (タグ, 名称, 期待する候補（強い順）)
    ({}, ["株式会社架空製鉄所"], ["steel_mill"]),
    ({}, ["テスト食品容器株式会社"], []),  # 除外語「食品容器」
    ({}, ["架空食品 工場"], ["food_factory"]),
    ({}, ["サンプル工業"], ["machinery_plant", "parts_factory"]),  # 弱い候補
    ({}, ["架空自動車部品工業"], ["parts_factory", "machinery_plant"]),  # 「自動車」は除外語で外れ、部品が強い
    ({}, ["ダミー運輸 物流センター"], ["warehouse"]),
    ({"product": "cement"}, ["架空セメント 湾岸工場"], ["cement_plant"]),
    ({"landuse": "quarry"}, [], ["limestone_quarry"]),
    ({"power": "plant", "plant:source": "coal"}, ["架空火力発電所"], ["power_plant"]),
    ({"power": "plant", "plant:source": "solar"}, ["架空太陽光発電所"], []),  # 除外語「太陽光」
    ({"industrial": "oil"}, [], ["oil_depot"]),
    ({}, ["架空化学 製薬工場"], ["chemical_plant"]),
    ({}, ["名前だけ"], []),
    ({"industrial": "refinery"}, ["架空製油所 食品工業"], ["refinery", "food_factory", "machinery_plant"]),  # 最大3つ、タグが先
]


@pytest.mark.parametrize("tags,names,want", BOUNDARY)
def test_hint_boundary_cases(tags: dict, names: list[str], want: list[str]) -> None:
    """FT-103：辞書の境界ケース表どおりの候補"""
    words = load_dict(HERE / "dict" / "keywords.tsv")
    got = [h["recipe"] for h in hints_for(tags, names, words)]
    assert got == want


def test_hint_recipes_exist_in_catalog() -> None:
    """辞書・タグの規則の種類は、アプリの種類（recipes.toml）にある"""
    import tomllib

    from freight_data.s40_hints import TAG_RULES

    cat = tomllib.loads((HERE.parent.parent / "crates/freight/freight-world/data/recipes.toml").read_text(encoding="utf-8"))
    ids = {r["id"] for r in cat["recipe"]}
    used = {w.recipe for w in load_dict(HERE / "dict" / "keywords.tsv")} | {r for _, _, r in TAG_RULES}
    assert used <= ids, used - ids


def test_package_has_no_names_and_ports(snapshot_dir: Path, tmp_path: Path) -> None:
    """FT-104・AC-F12-2：下絵DB・ODbL の提供物・出典一覧ができ、名称が残らない。FT-106：港"""
    out = run(snapshot_dir, tmp_path)
    db = out / "underlay.sqlite"
    raw = db.read_bytes()
    for n in NAMES.values():
        for part in n.split():
            assert part.encode("utf-8") not in raw, part
    for f in ["ATTRIBUTION.md", "ODbL_NOTICE.txt", "manifest.json"]:
        assert (out / f).exists()
    assert "OpenStreetMap" in (out / "ATTRIBUTION.md").read_text(encoding="utf-8")
    assert "ODbL" in (out / "ODbL_NOTICE.txt").read_text(encoding="utf-8")
    con = sqlite3.connect(db)
    assert dict(con.execute("SELECT key, value FROM meta"))["license"] == "ODbL-1.0"
    assert con.execute("PRAGMA application_id").fetchone()[0] == int.from_bytes(b"KRFU", "big")
    ports = {r[0]: r[1:] for r in con.execute("SELECT code, name, kind, enabled, area FROM port")}
    # 56条港湾は収録しない。地方港湾は既定で無効。港名に「港」を付ける
    assert set(ports) == {"13001", "13002", "13003", "13004"}
    assert ports["13001"][:3] == ("架空湾港", "strategic", 1)
    assert ports["13003"][0] == "第三架空港"
    assert ports["13004"][1:3] == ("local", 0)
    # 港 A に OSM の港域（800 m × 800 m）
    assert ports["13001"][3] is not None and ports["13002"][3] is None
    area = con.execute("SELECT area_m2 FROM port WHERE code = '13001'").fetchone()[0]
    assert abs(area / 640_000 - 1) < 0.02
    con.close()
    # 候補
    r = rows(db)
    assert json.loads(r["w1001"]["hints"])[0]["recipe"] == "steel_mill"
    assert json.loads(r["w1003"]["hints"]) == []
    assert [h["recipe"] for h in json.loads(r["w1013"]["hints"])] == ["cement_plant"]


def test_quality_report(snapshot_dir: Path, tmp_path: Path) -> None:
    """FT-105：品質レポートが生成される（名称の残り 0、港は日本の範囲内、公表値との差の指摘）"""
    out = run(snapshot_dir, tmp_path)
    res = q.check(out / "underlay.sqlite", out / "work" / "s10_underlay.jsonl", sources(tmp_path))
    assert res["name_leaks"] == 0
    assert res["ports_outside_japan"] == 0
    assert res["invalid"] == 0
    assert res["ports_by_kind"] == {"strategic": 1, "hub": 1, "major": 1, "local": 1}
    assert res["ports_count_mismatch"]["major"] == (1, 102)
    assert sum(len(v) for v in res["samples"].values()) >= 5
    md = q.report(res, "test")
    assert "名称の残り" in md and "国際戦略港湾" in md and "抜き取り" in md
    # 名称の残りを見つけられる（入力の名称を DB に書き込むと数える）
    con = sqlite3.connect(out / "underlay.sqlite")
    con.execute("UPDATE meta SET value = ? WHERE key = 'snapshot'", (NAMES["steel"],))
    con.commit()
    con.close()
    assert q.check(out / "underlay.sqlite", out / "work" / "s10_underlay.jsonl")["name_leaks"] >= 1
    # 入力の名称は s10 に残り、s40 以降の中間データには残らない
    assert any(r["names"] for r in read_jsonl(out / "work" / "s10_underlay.jsonl"))
    for f in ["s40_underlay.jsonl", "s50_underlay.jsonl"]:
        text = (out / "work" / f).read_text(encoding="utf-8")
        assert "製鉄所" not in text and "names" not in text


def test_semicolon_tags_no_tags_and_invalid_port_area(tmp_path: Path) -> None:
    """実データ向け：セミコロン複数値タグ・no タグ除外・自己交差港域の修復と小数係留延長"""
    from freight_data.s10_extract import category
    from freight_data.s60_ports import ports

    words = load_dict(HERE / "dict" / "keywords.tsv")
    assert [h["recipe"] for h in hints_for({"plant:source": "biomass;coal"}, [], words)] == ["power_plant"]
    assert [h["recipe"] for h in hints_for({"product": "lime; cement"}, [], words)] == ["cement_plant"]
    assert category({"industrial": "no"}) is None
    assert category({"harbour": "no"}) is None

    # 自己交差する港域と小数の mooringFacilitiesLength がクラッシュせず処理される
    gml = tmp_path / "c02.xml"
    gml.write_text(
        '<?xml version="1.0" encoding="UTF-8"?>'
        '<ksj:Dataset xmlns:ksj="http://nlftp.mlit.go.jp/ksj/schemas/ksj-app" '
        'xmlns:gml="http://www.opengis.net/gml/3.2" xmlns:xlink="http://www.w3.org/1999/xlink">'
        '<gml:Point gml:id="p0"><gml:pos>35.500000 139.800000</gml:pos></gml:Point>'
        '<ksj:PortAndHarbor gml:id="h0"><ksj:position xlink:href="#p0"/>'
        "<ksj:type2>13</ksj:type2><ksj:portCode>13999</ksj:portCode><ksj:portName>試験</ksj:portName>"
        "<ksj:mooringFacilitiesLength>1234.6</ksj:mooringFacilitiesLength></ksj:PortAndHarbor>"
        "</ksj:Dataset>",
        encoding="utf-8",
    )
    work = tmp_path / "work"
    work.mkdir()
    bowtie = {
        "id": "w99",
        "category": "port",
        "tags": {},
        "names": [],
        "geometry": {
            "type": "Polygon",
            "coordinates": [[[139.799, 35.499], [139.801, 35.501], [139.801, 35.499], [139.799, 35.501], [139.799, 35.499]]],
        },
    }
    (work / "s10_port_areas.jsonl").write_text(json.dumps(bowtie) + "\n", encoding="utf-8")
    res = ports(gml, work, work, None)
    assert res["s60_ports"] == 1 and res["s60_with_area"] == 1
    row = next(read_jsonl(work / "s60_ports.jsonl"))
    assert row["mooring_m"] == 1235
    assert shape(row["area"]).is_valid
    assert row["area_m2"] > 0


def test_committed_sample_is_up_to_date(tmp_path: Path) -> None:
    """アプリの試験用の下絵DB（fixtures/freight/underlay-test.sqlite）が今のツールの出力と同じ内容"""
    from freight_data.synthetic import sample

    fresh = sample(tmp_path / "u.sqlite", tmp_path / "w")
    committed = HERE.parent.parent / "fixtures" / "freight" / "underlay-test.sqlite"

    def dump(p: Path) -> list:
        con = sqlite3.connect(p)
        out = [list(con.execute(f"SELECT * FROM {t} ORDER BY 1")) for t in ("meta", "source", "underlay", "port")]
        out.append(con.execute("PRAGMA application_id").fetchone())
        con.close()
        return out

    assert dump(fresh) == dump(committed), "python -m freight_data sample で作り直してください"

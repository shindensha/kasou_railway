"""合成データ（F12 §3：CI は合成データで全段を通す。アプリの試験用の下絵DBにも使う）。

架空の工業地帯（東京湾岸の座標、社名を含む架空の名称）と架空の港。実在の企業・港とは関係ない。
"""

from __future__ import annotations

from pathlib import Path

from pyproj import Transformer

ORIGIN = (139.80, 35.50)  # 東京湾岸の架空の工業地帯
TF = Transformer.from_crs(
    f"+proj=aeqd +lat_0={ORIGIN[1]} +lon_0={ORIGIN[0]} +ellps=GRS80 +units=m", "EPSG:4326", always_xy=True
)

# 合成の名称（社名を含む）。出力のどこにも残ってはいけない
NAMES = {
    "steel": "株式会社架空製鉄所 湾岸工場",
    "food_container": "テスト食品容器株式会社",
    "logistics": "ダミー運輸 物流センター",
    "weak": "サンプル工業",
    "cement": "架空セメント 湾岸工場",
    "inner": "架空製鉄所 第二製鋼工場",
}


class OsmBuilder:
    def __init__(self) -> None:
        self.nodes: list[str] = []
        self.ways: list[str] = []
        self.rels: list[str] = []
        self.nid = 0
        self.wid = 0

    def node(self, x: float, y: float) -> int:
        self.nid += 1
        lon, lat = TF.transform(x, y)
        self.nodes.append(f'<node id="{self.nid}" version="1" lat="{lat:.9f}" lon="{lon:.9f}"/>')
        return self.nid

    def ring(self, pts: list[tuple[float, float]]) -> list[int]:
        ids = [self.node(x, y) for x, y in pts]
        return ids + [ids[0]]

    def way(self, nds: list[int], tags: dict[str, str] | None = None, wid: int | None = None) -> int:
        self.wid = wid or self.wid + 1
        t = "".join(f'<tag k="{k}" v="{v}"/>' for k, v in (tags or {}).items())
        nd = "".join(f'<nd ref="{n}"/>' for n in nds)
        self.ways.append(f'<way id="{self.wid}" version="1">{nd}{t}</way>')
        return self.wid

    def rect(self, x: float, y: float, w: float, h: float, tags: dict[str, str], wid: int | None = None) -> int:
        return self.way(self.ring([(x, y), (x + w, y), (x + w, y + h), (x, y + h)]), tags, wid)

    def multipolygon(self, rid: int, outer: list[int], inner: list[int], tags: dict[str, str]) -> None:
        m = "".join(f'<member type="way" ref="{w}" role="outer"/>' for w in outer)
        m += "".join(f'<member type="way" ref="{w}" role="inner"/>' for w in inner)
        t = "".join(f'<tag k="{k}" v="{v}"/>' for k, v in {"type": "multipolygon", **tags}.items())
        self.rels.append(f'<relation id="{rid}" version="1">{m}{t}</relation>')

    def write(self, path: Path) -> None:
        body = "\n".join(self.nodes + self.ways + self.rels)
        path.write_text(f'<?xml version="1.0" encoding="UTF-8"?>\n<osm version="0.6">\n{body}\n</osm>\n', encoding="utf-8")


def synthetic_osm(path: Path) -> None:
    b = OsmBuilder()
    # 1) 製鉄所の敷地（1,000 m × 600 m、landuse=industrial、名称に製鉄所）w1001
    b.rect(0, 0, 1000, 600, {"landuse": "industrial", "name": NAMES["steel"]}, wid=1001)
    # 2) その中の製鋼工場（building=industrial、200 m × 100 m）w1002：入れ子の子
    b.rect(100, 100, 200, 100, {"building": "industrial", "name": NAMES["inner"]}, wid=1002)
    # 3) 食品容器の工場（除外語：食品 → 候補にしない、弱い「工業」もない）w1003
    b.rect(1200, 0, 150, 100, {"landuse": "industrial", "name": NAMES["food_container"]}, wid=1003)
    # 4) 物流センター（building=warehouse、名称に運輸・物流）w1004
    b.rect(1500, 0, 120, 80, {"building": "warehouse", "name": NAMES["logistics"]}, wid=1004)
    # 5) 弱いキーワードだけ（工業）w1005
    b.rect(1700, 0, 60, 50, {"landuse": "industrial", "name": NAMES["weak"]}, wid=1005)
    # 6) 小さすぎる（20 m × 20 m ＝ 400 m²）w1006 → 除外
    b.rect(1800, 0, 20, 20, {"building": "factory"}, wid=1006)
    # 7) 同じ形の重複（w1007 と w1008）→ 1 つに
    b.rect(2000, 0, 100, 100, {"landuse": "industrial"}, wid=1007)
    b.rect(2000, 0, 100, 100, {"building": "industrial"}, wid=1008)
    # 8) 自己交差（蝶ネクタイ形）w1009 → 修復して残す
    b.way(b.ring([(2200, 0), (2400, 200), (2400, 0), (2200, 200)]), {"landuse": "industrial"}, wid=1009)
    # 9) 採石場（landuse=quarry）w1010、発電所（power=plant, coal）w1011、油槽所 w1012
    b.rect(0, 1000, 500, 400, {"landuse": "quarry"}, wid=1010)
    b.rect(600, 1000, 300, 300, {"power": "plant", "plant:source": "coal", "name": "架空火力発電所"}, wid=1011)
    b.rect(1000, 1000, 200, 200, {"industrial": "oil"}, wid=1012)
    # 10) セメント工場（タグ product=cement と名称）w1013
    b.rect(1300, 1000, 250, 200, {"man_made": "works", "product": "cement", "name": NAMES["cement"]}, wid=1013)
    # 11) 穴のあるマルチポリゴン r1：外 400 m × 400 m、穴 100 m × 100 m → 150,000 m²
    o = b.rect(0, 2000, 400, 400, {}, wid=1014)
    i = b.rect(150, 2150, 100, 100, {}, wid=1015)
    b.multipolygon(1, [o], [i], {"landuse": "industrial"})
    # 12) 港域（landuse=port）w1016：港 A の近く
    b.rect(3000, 0, 800, 800, {"landuse": "port"}, wid=1016)
    # 13) 対象外（住宅地）w1017
    b.rect(3000, 2000, 100, 100, {"landuse": "residential", "name": "架空住宅"}, wid=1017)
    b.write(path)


def synthetic_c02(path: Path) -> None:
    """国土数値情報 C02（JPGIS 2.1 GML）の形の合成データ。座標は「緯度 経度」。"""
    a = TF.transform(3400, 400)  # 港域の中
    ports = [
        ("13001", "架空湾", "11", a),
        ("13002", "第二架空", "12", TF.transform(10_000, 0)),
        ("13003", "第三架空港", "13", TF.transform(20_000, 0)),
        ("13004", "小架空", "14", TF.transform(30_000, 0)),
        ("13005", "五十六条", "15", TF.transform(40_000, 0)),
    ]
    pts = "".join(
        f'<gml:Point gml:id="p{i}"><gml:pos>{lat:.7f} {lon:.7f}</gml:pos></gml:Point>'
        for i, (_, _, _, (lon, lat)) in enumerate(ports)
    )
    feats = "".join(
        f'<ksj:PortAndHarbor gml:id="h{i}"><ksj:position xlink:href="#p{i}"/>'
        f"<ksj:type1>1</ksj:type1><ksj:type2>{t2}</ksj:type2>"
        f"<ksj:administrativeAreaCode>13101</ksj:administrativeAreaCode>"
        f"<ksj:portCode>{code}</ksj:portCode><ksj:portName>{name}</ksj:portName>"
        f"<ksj:boundaryLengthOfOutlyingFacility>100</ksj:boundaryLengthOfOutlyingFacility>"
        f"<ksj:mooringFacilitiesLength>{1000 * (i + 1)}</ksj:mooringFacilitiesLength>"
        f"<ksj:regularFerry>false</ksj:regularFerry></ksj:PortAndHarbor>"
        for i, (code, name, t2, _) in enumerate(ports)
    )
    path.write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<ksj:Dataset xmlns:ksj="http://nlftp.mlit.go.jp/ksj/schemas/ksj-app" '
        'xmlns:gml="http://www.opengis.net/gml/3.2" xmlns:xlink="http://www.w3.org/1999/xlink" gml:id="D1">'
        f"{pts}{feats}</ksj:Dataset>\n",
        encoding="utf-8",
    )




def sample(out: Path, work: Path) -> Path:
    """合成データから試験用の underlay.sqlite を作り、`out` に写す（アプリの E2E 用）。"""
    import shutil

    from .cli import HERE, build

    d = work / "in"
    d.mkdir(parents=True, exist_ok=True)
    synthetic_osm(d / "japan-latest.osm.pbf.osm")
    synthetic_c02(d / "C02-14.xml")
    s = (HERE / "sources.toml").read_text(encoding="utf-8")
    s = s.replace('file = "japan-latest.osm.pbf"', 'file = "japan-latest.osm.pbf.osm"')
    (work / "sources.toml").write_text(s, encoding="utf-8")
    b = build("sample", d, work / "build", sources_toml=work / "sources.toml", dict_path=HERE / "dict" / "keywords.tsv",
              overrides=HERE / "ports_overrides.toml", commit="sample")
    out.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(b / "underlay.sqlite", out)
    return out

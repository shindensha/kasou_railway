"""品質確認（F12 §4、FDEV-003、FT-105）：異常な輪郭・面積の分布・簡略化の差・名称の除去・港の件数と範囲・抜き取り。"""

from __future__ import annotations

import hashlib
import json
import math
import sqlite3
import tomllib
from pathlib import Path

from shapely.geometry import shape

from .common import geodesic_area, geodesic_perimeter, in_japan, read_jsonl

AREA_BINS = [1_000, 10_000, 100_000, 1_000_000, 10_000_000, math.inf]
THIN = 0.02  # 4πA/P² がこれ未満なら「極端に細長い」
REGIONS = [
    ("北海道", 139.0, 41.3, 146.0, 46.0),
    ("東北", 139.0, 36.8, 142.5, 41.3),
    ("関東", 138.4, 34.8, 141.0, 36.8),
    ("中部", 135.4, 34.5, 139.0, 38.6),
    ("近畿", 134.2, 33.4, 136.9, 35.8),
    ("中国・四国", 130.8, 32.7, 134.8, 35.6),
    ("九州", 128.5, 30.9, 132.1, 34.3),
    ("沖縄", 122.0, 24.0, 131.5, 28.5),
]


def region_of(lon: float, lat: float) -> str:
    for name, x0, y0, x1, y1 in REGIONS:
        if x0 <= lon <= x1 and y0 <= lat <= y1:
            return name
    return "その他"


def check(db: Path, names_from: Path | None = None, sources_toml: Path | None = None, sample_per_region: int = 5) -> dict:
    con = sqlite3.connect(db)
    r: dict = {}
    rows = con.execute(
        "SELECT id, source_ref, category, area_m2, area_display_m2, min_zoom, hints, geom FROM underlay ORDER BY id"
    ).fetchall()
    r["underlay"] = len(rows)
    r["by_category"] = {}
    hist = [0] * len(AREA_BINS)
    invalid = thin = over2 = nohint = 0
    samples: dict[str, list] = {}
    for id_, ref, cat, area, disp, mz, hints, geom in rows:
        r["by_category"][cat] = r["by_category"].get(cat, 0) + 1
        hist[next(i for i, b in enumerate(AREA_BINS) if area < b)] += 1
        g = shape(json.loads(geom))
        if not g.is_valid:
            invalid += 1
        p = geodesic_perimeter(g)
        if p > 0 and 4 * math.pi * geodesic_area(g) / (p * p) < THIN:
            thin += 1
        if area > 0 and abs(disp - area) / area > 0.02:
            over2 += 1
        if not json.loads(hints):
            nohint += 1
        c = g.representative_point()
        key = hashlib.sha256(ref.encode()).hexdigest()
        samples.setdefault(region_of(c.x, c.y), []).append((key, ref, cat, round(area), round(c.x, 5), round(c.y, 5)))
    r["area_histogram"] = hist
    r["invalid"] = invalid
    r["thin"] = thin
    r["simplify_over_2pct"] = over2
    r["without_hints"] = nohint
    r["samples"] = {
        k: [x[1:] for x in sorted(v)[:sample_per_region]] for k, v in sorted(samples.items())
    }
    # 名称の除去：入力の名称（2文字以上）が港以外の文字列に現れないこと（geom は座標数値以外を抽出して高速化）
    leaks = 0
    if names_from is not None and names_from.exists():
        names = {n for row in read_jsonl(names_from) for n in row.get("names", []) if len(n) >= 2}
        texts = [t for row in con.execute("SELECT source_ref, category, hints FROM underlay") for t in row if isinstance(t, str)]
        for (gstr,) in con.execute("SELECT geom FROM underlay"):
            if isinstance(gstr, str):
                gd = json.loads(gstr)
                if isinstance(gd, dict):
                    for k, v in gd.items():
                        if k not in ("type", "coordinates"):
                            texts.append(f"{k}:{v}")
                        elif k == "type" and isinstance(v, str):
                            texts.append(v)
        texts += [str(v) for row in con.execute("SELECT key, value FROM meta") for v in row]
        blob = "\n".join(texts)
        leaks = sum(1 for n in names if n in blob)
    r["name_leaks"] = leaks
    # 港
    ports = con.execute("SELECT kind, lon, lat, area FROM port").fetchall()
    r["ports"] = len(ports)
    r["ports_by_kind"] = {k: sum(1 for p in ports if p[0] == k) for k in ("strategic", "hub", "major", "local")}
    r["ports_outside_japan"] = sum(1 for p in ports if not in_japan(p[1], p[2]))
    r["ports_with_area"] = sum(1 for p in ports if p[3])
    if sources_toml is not None and sources_toml.exists():
        pub = tomllib.loads(sources_toml.read_text(encoding="utf-8"))["ports"].get("published_counts", {})
        r["ports_published"] = pub
        r["ports_count_mismatch"] = {
            k: (r["ports_by_kind"][k], pub[k]) for k in r["ports_by_kind"] if k in pub and r["ports_by_kind"][k] != pub[k]
        }
    con.close()
    return r


def report(res: dict, snapshot: str) -> str:
    lab = {"strategic": "国際戦略港湾", "hub": "国際拠点港湾", "major": "重要港湾", "local": "地方港湾"}
    cat = {"industrial": "工業用地・工場", "warehouse": "倉庫・物流", "quarry": "採石場・鉱山", "power": "発電所", "oil": "油槽所"}
    bins = ["1,000〜1万", "1万〜10万", "10万〜100万", "100万〜1,000万", "1,000万以上"]
    out = [f"# 下絵データの品質レポート（{snapshot}）", "", "## 下絵", "", f"- 輪郭：{res['underlay']} 件"]
    for k, v in sorted(res["by_category"].items()):
        out.append(f"  - {cat.get(k, k)}：{v} 件")
    out += [
        f"- 自己交差など正しくない輪郭：{res['invalid']} 件",
        f"- 極端に細長い輪郭（4πA/P² < {THIN}）：{res['thin']} 件",
        f"- 簡略化で面積が ±2% を超えて変わった輪郭：{res['simplify_over_2pct']} 件",
        f"- 種類の候補がない輪郭：{res['without_hints']} 件",
        f"- 名称の残り（入力の名称が出力に現れた数）：**{res['name_leaks']}**",
        "",
        "| 面積 [m²] | 件数 |",
        "|---|---|",
    ]
    out += [f"| {b} | {n} |" for b, n in zip(bins, res["area_histogram"][1:])]
    out += ["", "## 港", "", f"- 港：{res['ports']} 件（港域あり {res['ports_with_area']} 件）、日本の範囲の外：**{res['ports_outside_japan']}**", ""]
    out += ["| 種別 | 件数 | 公表値 |", "|---|---|---|"]
    pub = res.get("ports_published", {})
    for k, n in res["ports_by_kind"].items():
        out.append(f"| {lab[k]} | {n} | {pub.get(k, '―')} |")
    if res.get("ports_count_mismatch"):
        out += ["", f"公表値（{pub.get('as_of', '')}）と件数が違う種別があります。データの整備時点を確かめ、必要なら `ports_overrides.toml` で種別を最新にしてください。"]
    out += ["", "## 抜き取り確認（地方ごと。地図と重ねて形を確かめる）", ""]
    for region, items in res["samples"].items():
        out.append(f"- {region}：" + "、".join(f"{ref}（{c}、{a:,} m²、{x}, {y}）" for ref, c, a, x, y in items))
    return "\n".join(out) + "\n"

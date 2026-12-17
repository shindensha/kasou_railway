"""s90：同梱形式（underlay.sqlite）・ODbL の提供物・出典一覧の生成（F03 §8、FDAT-010・FDAT-013、FT-104）。

underlay.sqlite は下絵（輪郭・面積・種類候補）と港（位置・港名・種別・港域）を持つ。
OSM からの派生データベースなので ODbL で提供し、同じフォルダに説明（ODbL_NOTICE.txt）と
出典一覧（ATTRIBUTION.md）を置く。名称は港名だけ（公共施設）。工場の名称・社名は持たない。

同じ入力から同じファイル（バイト一致）を作るため、日時は書かず、行は ID の順に入れる。
"""

from __future__ import annotations

import json
import sqlite3
from pathlib import Path

from .common import dumps, read_jsonl

FORMAT_VERSION = 1
# SQLite の application_id（F11：'KRFU'）
APPLICATION_ID = int.from_bytes(b"KRFU", "big")

SCHEMA = """
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE source (id TEXT PRIMARY KEY, name TEXT NOT NULL, url TEXT NOT NULL, license TEXT NOT NULL,
  attribution TEXT NOT NULL, sha256 TEXT);
CREATE TABLE underlay (
  id INTEGER PRIMARY KEY,
  source_ref TEXT NOT NULL UNIQUE,   -- OSM の w<ID> / r<ID>
  category TEXT NOT NULL CHECK (category IN ('industrial','warehouse','quarry','power','oil')),
  area_m2 REAL NOT NULL,             -- 簡略化前の測地線面積（採用時の面積）
  area_display_m2 REAL NOT NULL,     -- 簡略化後の面積
  parent INTEGER REFERENCES underlay(id),
  min_zoom INTEGER NOT NULL,
  hints TEXT NOT NULL,               -- [{"recipe":…,"strength":…}]
  lon_min REAL NOT NULL, lat_min REAL NOT NULL, lon_max REAL NOT NULL, lat_max REAL NOT NULL,
  geom TEXT NOT NULL                 -- GeoJSON の Polygon / MultiPolygon（簡略化後）
);
CREATE INDEX underlay_bbox ON underlay (lon_min, lat_min, lon_max, lat_max);
CREATE TABLE port (
  id INTEGER PRIMARY KEY,
  code TEXT NOT NULL UNIQUE,         -- 港湾コード
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('strategic','hub','major','local')),
  enabled INTEGER NOT NULL,          -- 既定で有効か（地方港湾は無効）
  lon REAL NOT NULL, lat REAL NOT NULL,
  mooring_m INTEGER NOT NULL,        -- 係留施設延長 [m]
  area_m2 REAL NOT NULL,
  area TEXT                          -- 港域（GeoJSON、なければ NULL）
);
"""


def _bbox(geom: dict) -> tuple[float, float, float, float]:
    xs: list[float] = []
    ys: list[float] = []

    def walk(c):
        if c and isinstance(c[0], (int, float)):
            xs.append(c[0])
            ys.append(c[1])
        else:
            for x in c:
                walk(x)

    walk(geom["coordinates"])
    return (min(xs), min(ys), max(xs), max(ys))


def _oid_key(oid: str) -> tuple[str, int]:
    return (oid[0], int(oid[1:]))


def package(in_dir: Path, out_dir: Path, snapshot: str, sources: dict, hashes: dict[str, str]) -> dict[str, int]:
    db = out_dir / "underlay.sqlite"
    if db.exists():
        db.unlink()
    con = sqlite3.connect(db)
    con.execute("PRAGMA page_size = 4096")
    con.execute(f"PRAGMA application_id = {APPLICATION_ID}")
    con.execute("PRAGMA journal_mode = DELETE")
    con.executescript(SCHEMA)
    meta = {
        "format_version": str(FORMAT_VERSION),
        "snapshot": snapshot,
        "license": "ODbL-1.0",
        "attribution": "© OpenStreetMap contributors / 国土数値情報（港湾データ）（国土交通省）",
    }
    con.executemany("INSERT INTO meta VALUES (?, ?)", sorted(meta.items()))
    for sid in sorted(sources):
        s = sources[sid]
        con.execute(
            "INSERT INTO source VALUES (?, ?, ?, ?, ?, ?)",
            (sid, s["name"], s["url"], s["license"], s["attribution"], hashes.get(sid)),
        )
    rows = sorted(read_jsonl(in_dir / "s50_underlay.jsonl"), key=lambda r: _oid_key(r["id"]))
    num = {r["id"]: i + 1 for i, r in enumerate(rows)}
    for r in rows:
        b = _bbox(r["geometry"])
        con.execute(
            "INSERT INTO underlay VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (
                num[r["id"]],
                r["id"],
                r["category"],
                round(r["area_m2"], 2),
                round(r["area_display_m2"], 2),
                num.get(r.get("parent")) if r.get("parent") else None,
                r["min_zoom"],
                dumps(r["hints"]),
                *b,
                dumps(r["geometry"]),
            ),
        )
    nports = 0
    pf = in_dir / "s60_ports.jsonl"
    if pf.exists():
        ports = sorted(read_jsonl(pf), key=lambda r: r["id"])
        for i, p in enumerate(ports):
            con.execute(
                "INSERT INTO port VALUES (?,?,?,?,?,?,?,?,?,?)",
                (
                    i + 1,
                    p["id"],
                    p["name"],
                    p["kind"],
                    int(p["enabled"]),
                    p["lon"],
                    p["lat"],
                    p["mooring_m"],
                    round(p["area_m2"], 2),
                    dumps(p["area"]) if p["area"] else None,
                ),
            )
        nports = len(ports)
    con.commit()
    con.execute("VACUUM")
    con.close()
    write_notices(out_dir, snapshot, sources)
    return {"s90_underlay": len(rows), "s90_ports": nports}


def write_notices(out_dir: Path, snapshot: str, sources: dict) -> None:
    lines = [
        f"# 出典一覧（下絵データ {snapshot}）",
        "",
        "創造貨物鉄路の下絵データ（underlay.sqlite）は、次のデータを加工して作成しています。",
        "",
        "| 出典 | 使ったもの | ライセンス・利用条件 | 表示 |",
        "|---|---|---|---|",
    ]
    what = {"osm": "工業用地・工場・倉庫・採石場・発電所・油槽所・港域の輪郭", "ports": "港の位置・港名・種別・係留施設延長"}
    for sid in sorted(sources):
        s = sources[sid]
        lines.append(f"| [{s['name']}]({s['url']}) | {what.get(sid, '')} | [{s['license']}]({s['license_url']}) | {s['attribution']} |")
    lines += [
        "",
        "工場の名称・社名は収録していません（名称は種類の候補を作るためだけに使い、保存していません）。",
        "",
    ]
    (out_dir / "ATTRIBUTION.md").write_text("\n".join(lines), encoding="utf-8", newline="\n")
    notice = f"""underlay.sqlite（{snapshot}）は OpenStreetMap のデータから作った派生データベースです。

このデータベースは Open Database License (ODbL) v1.0 の下で提供します。
https://opendatacommons.org/licenses/odbl/1-0/

© OpenStreetMap contributors  https://www.openstreetmap.org/copyright

港のデータ（port 表）は 国土数値情報（港湾データ）（国土交通省）を加工して作成したものです。
https://nlftp.mlit.go.jp/ksj/

作り方：tools/freight-data（同じ入力と manifest.json から同じファイルを作れます）。
"""
    (out_dir / "ODbL_NOTICE.txt").write_text(notice, encoding="utf-8", newline="\n")


def write_manifest(out_dir: Path, snapshot: str, commit: str, hashes: dict[str, str], counts: dict[str, int]) -> None:
    m = {"snapshot": snapshot, "tool_commit": commit, "inputs_sha256": hashes, "counts": counts}
    (out_dir / "manifest.json").write_text(
        json.dumps(m, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n"
    )

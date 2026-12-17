"""コマンド：fetch（入力の取得）、build（全段）、quality（品質レポート）。

    python -m freight_data fetch --snapshot 2026-12       # 要インターネット（開発者の PC で実行）
    python -m freight_data build --snapshot 2026-12 [--input data_in/2026-12] [--out build]
    python -m freight_data quality build/2026-12/underlay.sqlite
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import tomllib
from pathlib import Path

from . import quality as q
from .common import sha256_file
from .s10_extract import extract
from .s20_normalize import normalize
from .s30_filter import filter_rows
from .s40_hints import hints
from .s50_simplify import simplify
from .s60_ports import ports
from .s90_package import package, write_manifest

HERE = Path(__file__).resolve().parent.parent


def tool_commit() -> str:
    try:
        return subprocess.run(
            ["git", "rev-parse", "HEAD"], cwd=HERE, capture_output=True, text=True, check=True
        ).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return "unknown"


def fetch(snapshot: str, input_dir: Path, sources_toml: Path) -> None:
    """入力を取得し、取得日とハッシュを fetched.json に記録する（FT-101）。"""
    import datetime
    import io
    import json
    import shutil
    import urllib.request
    import zipfile

    src = tomllib.loads(sources_toml.read_text(encoding="utf-8"))
    input_dir.mkdir(parents=True, exist_ok=True)
    rec = {}
    osm = input_dir / src["osm"]["file"]
    print(f"取得：{src['osm']['url']}")
    req_osm = urllib.request.Request(src["osm"]["url"], headers={"User-Agent": "kasou-railway-freight-data/0.1"})
    part = osm.with_suffix(osm.suffix + ".part")
    with urllib.request.urlopen(req_osm, timeout=120) as r, part.open("wb") as f:
        shutil.copyfileobj(r, f)
    part.replace(osm)
    rec["osm"] = {"url": src["osm"]["url"], "sha256": sha256_file(osm)}
    url = src["ports"].get("download")
    if url:
        print(f"取得：{url}")
        req_ports = urllib.request.Request(url, headers={"User-Agent": "kasou-railway-freight-data/0.1"})
        with urllib.request.urlopen(req_ports, timeout=120) as r:
            z = zipfile.ZipFile(io.BytesIO(r.read()))
        xml = max((i for i in z.infolist() if i.filename.lower().endswith(".xml")), key=lambda i: i.file_size)
        out = input_dir / src["ports"]["file"]
        out.write_bytes(z.read(xml))
        rec["ports"] = {"url": url, "member": xml.filename, "sha256": sha256_file(out)}
    rec["retrieved"] = datetime.date.today().isoformat()
    (input_dir / "fetched.json").write_text(json.dumps(rec, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def build(snapshot: str, input_dir: Path, out_root: Path, *, sources_toml: Path, dict_path: Path,
          overrides: Path | None, commit: str | None = None) -> Path:
    src = tomllib.loads(sources_toml.read_text(encoding="utf-8"))
    out = out_root / snapshot
    work = out / "work"
    work.mkdir(parents=True, exist_ok=True)
    osm = input_dir / src["osm"]["file"]
    if not osm.exists():
        raise SystemExit(f"OSM の入力がありません：{osm}（{src['osm']['url']} から取得してください）")
    hashes = {"osm": sha256_file(osm)}
    counts: dict[str, int] = {}
    counts |= extract(osm, work)
    counts |= normalize(work, work)
    counts |= filter_rows(work, work)
    counts |= hints(work, work, dict_path)
    counts |= simplify(work, work)
    port_src = input_dir / src["ports"]["file"]
    if port_src.exists():
        hashes["ports"] = sha256_file(port_src)
        counts |= ports(port_src, work, work, overrides)
    else:
        (work / "s60_ports.jsonl").unlink(missing_ok=True)
        print(f"港の入力がありません（港は空）：{port_src}", file=sys.stderr)
    sources = {k: v for k, v in src.items() if k in hashes}
    counts |= package(work, out, snapshot, sources, hashes)
    write_manifest(out, snapshot, commit or tool_commit(), hashes, counts)
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="freight-data", description="下絵データ・港データの構築（F12）")
    sub = ap.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("fetch", help="入力（OSM 日本抽出・国土数値情報の港湾）を取得する（要インターネット）")
    f.add_argument("--snapshot", required=True)
    f.add_argument("--input", type=Path)
    f.add_argument("--sources", type=Path, default=HERE / "sources.toml")
    b = sub.add_parser("build", help="全段を実行して underlay.sqlite を作る")
    b.add_argument("--snapshot", required=True)
    b.add_argument("--input", type=Path, help="入力のフォルダ（既定 data_in/<スナップショット>）")
    b.add_argument("--out", type=Path, default=HERE / "build")
    b.add_argument("--sources", type=Path, default=HERE / "sources.toml")
    b.add_argument("--dict", type=Path, default=HERE / "dict" / "keywords.tsv")
    b.add_argument("--overrides", type=Path, default=HERE / "ports_overrides.toml")
    sm = sub.add_parser("sample", help="合成データから試験用の underlay.sqlite を作る（アプリの E2E 用）")
    sm.add_argument("--out", type=Path, default=HERE.parent.parent / "fixtures" / "freight" / "underlay-test.sqlite")
    qq = sub.add_parser("quality", help="品質レポートを作る")
    qq.add_argument("db", type=Path)
    qq.add_argument("--sources", type=Path, default=HERE / "sources.toml")
    qq.add_argument("--report-dir", type=Path, default=HERE.parent.parent / "data_reports")
    a = ap.parse_args(argv)
    if a.cmd == "fetch":
        fetch(a.snapshot, a.input or HERE / "data_in" / a.snapshot, a.sources)
        return 0
    if a.cmd == "sample":
        import tempfile

        from .synthetic import sample

        with tempfile.TemporaryDirectory() as t:
            print(f"作成しました：{sample(a.out, Path(t))}")
        return 0
    if a.cmd == "build":
        out = build(a.snapshot, a.input or HERE / "data_in" / a.snapshot, a.out, sources_toml=a.sources,
                    dict_path=a.dict, overrides=a.overrides)
        print(f"作成しました：{out / 'underlay.sqlite'}")
        return 0
    res = q.check(a.db, a.db.parent / "work" / "s10_underlay.jsonl", a.sources)
    snap = a.db.parent.name
    a.report_dir.mkdir(parents=True, exist_ok=True)
    path = a.report_dir / f"{snap}.md"
    path.write_text(q.report(res, snap), encoding="utf-8", newline="\n")
    print(f"品質レポート：{path}")
    bad = res["name_leaks"] > 0 or res["ports_outside_japan"] > 0 or res["invalid"] > 0
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

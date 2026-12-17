"""s40：タグと名称から種類の候補（最大3つ）を作り、名称を捨てる（F03 §2.4、FDAT-007・FDAT-008、FT-103）。

強さ：タグ 3 ＞ 名称の強いキーワード 2 ＞ 名称の弱いキーワード 1。同じ種類は強いほうだけ残す。
同じ強さは辞書の行の順（タグは規則の順）。候補はあくまで提案で、採用時にプレイヤーが選ぶ。
この段の出力には名称もタグも残さない（種類候補と下絵の種別だけ）。
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from .common import read_jsonl, write_jsonl

MAX_HINTS = 3
STRENGTH = {"tag": 3, "strong": 2, "weak": 1}


@dataclass(frozen=True)
class Keyword:
    keyword: str
    recipe: str
    strength: str
    exclude: tuple[str, ...]


def load_dict(path: Path) -> list[Keyword]:
    out = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        cols = line.split("\t")
        if len(cols) < 3:
            raise ValueError(f"辞書の行が正しくありません：{line!r}")
        kw, recipe, strength = cols[0].strip(), cols[1].strip(), cols[2].strip()
        if strength not in ("strong", "weak"):
            raise ValueError(f"強さは strong か weak：{line!r}")
        exc = tuple(x.strip() for x in (cols[3] if len(cols) > 3 else "").split(",") if x.strip())
        out.append(Keyword(kw, recipe, strength, exc))
    return out


# タグの規則（キー, 値（None は何でも）, 種類）。上から順に強い
TAG_RULES: list[tuple[str, str | None, str]] = [
    ("product", "cement", "cement_plant"),
    ("product", "steel", "steel_mill"),
    ("product", "paper", "paper_mill"),
    ("product", "food", "food_factory"),
    ("product", "chemicals", "chemical_plant"),
    ("product", "oil", "refinery"),
    ("industrial", "refinery", "refinery"),
    ("industrial", "steelmaker", "steel_mill"),
    ("industrial", "cement", "cement_plant"),
    ("industrial", "chemical", "chemical_plant"),
    ("industrial", "paper_mill", "paper_mill"),
    ("industrial", "food", "food_factory"),
    ("industrial", "brewery", "food_factory"),
    ("industrial", "car_manufacturer", "auto_plant"),
    ("industrial", "electronics", "electronics_plant"),
    ("industrial", "sawmill", "paper_mill"),
    ("industrial", "recycling", "recycling"),
    ("industrial", "scrap_yard", "recycling"),
    ("industrial", "warehouse", "warehouse"),
    ("industrial", "oil", "oil_depot"),
    ("industrial", "fuel", "oil_depot"),
    ("industrial", "mine", "coal_mine"),
    ("building", "warehouse", "warehouse"),
    ("landuse", "quarry", "limestone_quarry"),
    ("plant:source", "coal", "power_plant"),
]


def hints_for(tags: dict[str, str], names: list[str], words: list[Keyword]) -> list[dict]:
    """種類の候補（強い順、最大3つ）。各要素は {"recipe", "strength"}。"""
    found: dict[str, int] = {}
    order: list[str] = []

    def add(recipe: str, s: int) -> None:
        if recipe not in found:
            order.append(recipe)
            found[recipe] = s
        elif s > found[recipe]:
            found[recipe] = s

    for key, val, recipe in TAG_RULES:
        v = tags.get(key)
        if v is not None and (val is None or v == val or val in (x.strip() for x in v.split(";"))):
            add(recipe, STRENGTH["tag"])
    text = " ".join(names)
    for w in words:
        if w.keyword in text and not any(e in text for e in w.exclude):
            add(w.recipe, STRENGTH[w.strength])
    ranked = sorted(order, key=lambda r: (-found[r], order.index(r)))
    return [{"recipe": r, "strength": found[r]} for r in ranked[:MAX_HINTS]]


def hints(in_dir: Path, out_dir: Path, dict_path: Path) -> dict[str, int]:
    words = load_dict(dict_path)
    rows = []
    with_hint = 0
    for r in read_jsonl(in_dir / "s30_underlay.jsonl"):
        h = hints_for(r.get("tags", {}), r.get("names", []), words)
        with_hint += 1 if h else 0
        out = {k: v for k, v in r.items() if k not in ("names", "tags")}
        out["hints"] = h
        rows.append(out)
    n = write_jsonl(out_dir / "s40_underlay.jsonl", rows)
    return {"s40_underlay": n, "s40_with_hints": with_hint}

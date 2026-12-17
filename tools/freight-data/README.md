# freight-data（下絵データ・港データの構築ツール、開発用）

設計：[F12](../../docs/freight_design/F12_data_pipeline_tools.md)。配布物には含めない（成果物の `underlay.sqlite` だけを同梱する）。

```text
cd tools/freight-data
uv sync --extra test                                   # または pip install -e .[test]
uv run freight-data fetch --snapshot 2026-12           # OSM 日本抽出と国土数値情報（港湾）を data_in/2026-12/ へ（要インターネット）
uv run freight-data build --snapshot 2026-12           # build/2026-12/underlay.sqlite・manifest.json・ATTRIBUTION.md・ODbL_NOTICE.txt
uv run freight-data quality build/2026-12/underlay.sqlite   # data_reports/2026-12.md
uv run pytest                                          # 合成データで全段を通す
```

| 段 | 内容 |
|---|---|
| s10_extract | OSM から下絵候補（工業用地・工場・倉庫・採石場・発電所・油槽所）と港域の輪郭を抽出 |
| s20_normalize | 自己交差などの修復、測地線面積（GRS80）、入れ子の親子付け |
| s30_filter | 1,000 m² 未満と重複を除く |
| s40_hints | タグ・名称から種類の候補（最大3つ、`dict/keywords.tsv`）。名称はここで捨てる |
| s50_simplify | 表示用の簡略化（2 m）と表示を始める拡大率 |
| s60_ports | 国土数値情報（港湾）の港の位置・名称・種別、OSM の港域の割り当て |
| s90_package | `underlay.sqlite`、ODbL の説明、出典一覧 |

中間データは `build/<スナップショット>/work/*.jsonl`（ID の順の JSON Lines）。同じ入力から同じ出力（バイト一致）を作る。
港の種別が国土数値情報の整備時点から変わった港は `ports_overrides.toml` で上書きする。

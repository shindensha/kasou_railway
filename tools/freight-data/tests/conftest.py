"""テストの合成データ（freight_data.synthetic）。"""

from __future__ import annotations

from pathlib import Path

import pytest

from freight_data.synthetic import NAMES, synthetic_c02, synthetic_osm  # noqa: F401


@pytest.fixture()
def snapshot_dir(tmp_path: Path) -> Path:
    d = tmp_path / "data_in" / "test"
    d.mkdir(parents=True)
    synthetic_osm(d / "japan-latest.osm.pbf.osm")
    synthetic_c02(d / "C02-14.xml")
    return d

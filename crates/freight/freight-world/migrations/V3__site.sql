-- 貨物拡張スキーマ v3（FT-206・FT-209、F11 §3）：プレイヤーが置いた拠点（工場・倉庫・消費地など）。
-- 形と面積は拠点ごとに持つ（下絵から採用しても、下絵の更新の影響を受けない）。港は f_port（FT-212）。
CREATE TABLE f_site (
  id INTEGER PRIMARY KEY,
  recipe TEXT NOT NULL,                 -- 種類の ID（同梱の既定値か f_recipe.key）
  name TEXT NOT NULL,
  lon REAL NOT NULL, lat REAL NOT NULL, -- 代表点（多角形は重心）
  area_m2 REAL NOT NULL CHECK (area_m2 >= 0),
  geom_json TEXT,                       -- [[経度, 緯度], …]（点で置いた拠点は NULL）
  origin TEXT NOT NULL CHECK (origin IN ('underlay','drawn','starter','scenario')),
  underlay_key TEXT,                    -- 採用元の下絵（記録のみ、FT-207）
  capacity_factor REAL NOT NULL DEFAULT 1.0 CHECK (capacity_factor > 0),
  storage_floors INTEGER NOT NULL DEFAULT 1 CHECK (storage_floors >= 1),
  population INTEGER,                   -- 消費地の人口
  active INTEGER NOT NULL DEFAULT 1
);

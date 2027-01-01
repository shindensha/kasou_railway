-- 貨物拡張スキーマ v7（FT-401、F05 §1・§3・§5.1）：貨物駅の荷役区間とコンテナホーム。
-- 区画（操車場・引き込み線・コンテナホーム）は線路の用途（track_role）から決まるので、表は持たない。
-- 線路（segment）・駅（station）は共有の表なので外部キーは張らない（線路・駅の編集が同じ操作で直す）。
CREATE TABLE f_loading_spot (            -- 引き込み線の荷役区間（荷役の能力は FT-403 で足す）
  id INTEGER PRIMARY KEY,
  station_id INTEGER NOT NULL,
  name TEXT NOT NULL,
  segment_id INTEGER NOT NULL,
  from_m REAL NOT NULL, to_m REAL NOT NULL,  -- 線路の a 端からの範囲
  site_id INTEGER                            -- 選んだ拠点（NULL は 200 m 以内で最も近い拠点）
);
CREATE TABLE f_container_platform (      -- コンテナホーム（荷役機械・ストックは FT-404 で足す）
  id INTEGER PRIMARY KEY,
  station_id INTEGER NOT NULL,
  name TEXT NOT NULL
);
CREATE TABLE f_platform_track (          -- コンテナホームに面する荷役線
  platform_id INTEGER NOT NULL REFERENCES f_container_platform(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  segment_id INTEGER NOT NULL,
  from_m REAL NOT NULL, to_m REAL NOT NULL,
  PRIMARY KEY (platform_id, seq)
);

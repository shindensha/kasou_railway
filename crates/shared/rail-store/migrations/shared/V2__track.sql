-- 共通スキーマ v2：線路網（創造鉄路 10章 §4.2 の一部、T-111・T-112・T-116）
-- 10章からの省略（後の版で追加）：uuid 列、駅との関連、h_elements_cache・ground_profile（地表は標高タイルから再計算）、
-- speed_restriction・dead_section の表（デッドセクションは segment.dead_section に持つ）。
-- キロ程の飛びは線路上の位置で持つ（line.km_breaks、線形を変えても追従させるため）。
CREATE TABLE node (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('end','joint','switch','crossing','buffer','boundary')),
  lon REAL NOT NULL, lat REAL NOT NULL, z_rail REAL
);
CREATE TABLE segment (
  id INTEGER PRIMARY KEY,
  node_a INTEGER NOT NULL REFERENCES node(id), node_b INTEGER NOT NULL REFERENCES node(id),
  length_m REAL NOT NULL CHECK (length_m > 0),
  track_class TEXT NOT NULL CHECK (track_class IN ('main','submain','siding','depot')),
  gauges TEXT NOT NULL,                        -- '1067' | '1435' | '1067,1435'
  electrification TEXT NOT NULL,               -- 'none' | 'dc1500' | 'ac20000_50' …
  max_speed_kmh INTEGER,
  dead_section TEXT CHECK (dead_section IN ('dc_ac','ac_frequency','ac_phase')),
  parent_segment INTEGER REFERENCES segment(id),  -- 並行線の親（線形は親から作り直す）
  offset_m REAL,                                -- 親からの横のずれ（左が正）
  CHECK (node_a <> node_b)
);
CREATE INDEX segment_parent ON segment(parent_segment);
CREATE TABLE switch (
  node_id INTEGER PRIMARY KEY REFERENCES node(id) ON DELETE CASCADE,
  number INTEGER,
  leg_toe INTEGER NOT NULL REFERENCES segment(id),
  leg_normal INTEGER NOT NULL REFERENCES segment(id),
  leg_reverse INTEGER REFERENCES segment(id)
);
CREATE TABLE h_ip (                            -- 平面線形の交点（並行線は持たない）
  segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  lon REAL NOT NULL, lat REAL NOT NULL, radius_m REAL,
  radius_mode TEXT NOT NULL CHECK (radius_mode IN ('auto','manual')),
  transition TEXT NOT NULL DEFAULT 'auto' CHECK (transition IN ('auto','none')),
  PRIMARY KEY (segment_id, seq)
);
CREATE TABLE v_ip (                            -- 縦断の変化点（並行線は親と共有）
  segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  s_m REAL NOT NULL, z_m REAL NOT NULL, rv_m REAL, locked INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (segment_id, seq)
);
CREATE TABLE structure_span (                  -- 手動で指定した構造物（自動判定は毎回計算）
  id INTEGER PRIMARY KEY, segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE,
  from_m REAL NOT NULL, to_m REAL NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('at_grade','embankment','cut','viaduct','bridge','tunnel','slope')),
  manual INTEGER NOT NULL DEFAULT 1, CHECK (to_m > from_m)
);
CREATE TABLE line (
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, color TEXT,
  km_origin_m REAL NOT NULL DEFAULT 0,
  km_breaks TEXT NOT NULL DEFAULT '[]'          -- [{"seg":id,"offset_m":m,"km_m":m}]
);
CREATE TABLE line_segment (
  line_id INTEGER NOT NULL REFERENCES line(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  segment_id INTEGER NOT NULL REFERENCES segment(id),
  dir TEXT NOT NULL CHECK (dir IN ('ab','ba')),
  PRIMARY KEY (line_id, seq)
);

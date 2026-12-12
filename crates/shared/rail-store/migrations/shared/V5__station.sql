-- 共通スキーマ v5：駅・ホーム・線路の役割・分岐器の制限速度（10章 §4.3、T-201〜T-204、CR-02）
-- 10章からの省略：uuid・略称・最小停車時間などの駅の属性（ダイヤの段階で追加）、配線図の手動の座標
-- （配線図は線形から自動で作る）、留置線（T-213）。線路の役割は線路全体に付ける（駅の線路は分岐器で分かれている）。
ALTER TABLE switch ADD COLUMN speed_kmh REAL;   -- 分岐側の制限速度の上書き（NULL なら番数から）
CREATE TABLE station (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('passenger','freight','signalbox','junction','depot',
                                     'yard','siding','container_terminal')),
  area_json TEXT NOT NULL                        -- [[経度, 緯度], …]
);
CREATE TABLE track_role (
  segment_id INTEGER PRIMARY KEY REFERENCES segment(id) ON DELETE CASCADE,
  number TEXT NOT NULL DEFAULT '',               -- 番線名
  uses TEXT NOT NULL DEFAULT ''                  -- 'through,refuge,…,arrival_departure,classification,…'
);
CREATE TABLE platform_face (
  id INTEGER PRIMARY KEY,
  station_id INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
  segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE,
  from_m REAL NOT NULL, to_m REAL NOT NULL,
  side TEXT NOT NULL CHECK (side IN ('left','right')),
  platform_group TEXT NOT NULL DEFAULT '',
  effective_len_m REAL NOT NULL
);
CREATE INDEX platform_face_segment ON platform_face(segment_id);

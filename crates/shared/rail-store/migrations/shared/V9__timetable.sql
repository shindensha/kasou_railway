-- 共通スキーマ v9：ダイヤ（T-401・T-402・T-405、DES-10 §5 のうち列車と停車）。
-- 種別・ダイヤの版・列車・停車。パターン・連結解結・曜日の種類は後の段階（T-408・T-411・T-410）で足す。
-- 駅・線路は編集で番号が変わることがある（駅を置くと線路が分かれる）ので、列車からは外部キーを張らず、
-- 計算のときに見つからなければ理由を出す。
CREATE TABLE service_kind (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  color TEXT NOT NULL,                       -- '#rrggbb'
  line_style TEXT NOT NULL DEFAULT 'solid' CHECK (line_style IN ('solid','dashed','dashdot')),
  priority REAL NOT NULL DEFAULT 1,
  default_stop_rule TEXT NOT NULL DEFAULT 'all' CHECK (default_stop_rule IN ('all','ends')),
  is_freight INTEGER NOT NULL DEFAULT 0
);
INSERT INTO service_kind (id, name, color, line_style, priority, default_stop_rule, is_freight) VALUES
  (1, '高速貨物A', '#c0392b', 'dashdot', 3, 'ends', 1),
  (2, '高速貨物B', '#d35400', 'dashdot', 2.5, 'ends', 1),
  (3, '専用貨物', '#2c3e50', 'dashdot', 2, 'ends', 1),
  (4, '臨時貨物', '#7f8c8d', 'dashdot', 1, 'ends', 1),
  (5, '普通', '#2c6fbb', 'solid', 1, 'all', 0),
  (6, '快速', '#e67e22', 'solid', 2, 'ends', 0),
  (7, '回送', '#95a5a6', 'dashed', 0.5, 'ends', 0);
CREATE TABLE timetable_version (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  parent_id INTEGER REFERENCES timetable_version(id),
  is_active INTEGER NOT NULL DEFAULT 0,
  note TEXT
);
INSERT INTO timetable_version (id, name, created_at, is_active) VALUES (1, '基本ダイヤ', 0, 1);
CREATE TABLE train (
  id INTEGER PRIMARY KEY,
  version_id INTEGER NOT NULL REFERENCES timetable_version(id) ON DELETE CASCADE,
  number TEXT NOT NULL,
  kind_id INTEGER NOT NULL REFERENCES service_kind(id),
  name TEXT,
  day_mask INTEGER NOT NULL DEFAULT 1,
  consist_id INTEGER,                        -- 編成（なければ走行計算できない）
  via_json TEXT NOT NULL,                    -- {"line_id":…, "reverse":…}
  margin_json TEXT NOT NULL,                 -- 余裕時分（rail_timetable::MarginSpec）
  priority REAL,
  no_auto INTEGER NOT NULL DEFAULT 0,
  is_deadhead INTEGER NOT NULL DEFAULT 0,
  UNIQUE (version_id, number, day_mask)
);
CREATE TABLE train_stop (
  train_id INTEGER NOT NULL REFERENCES train(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  station_id INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('origin','stop','pass','opstop','terminus')),
  arr_ms INTEGER,
  dep_ms INTEGER,
  track_segment INTEGER,                     -- 番線（線路）。なければ路線の線路
  track_pinned INTEGER NOT NULL DEFAULT 0,
  time_pinned INTEGER NOT NULL DEFAULT 0,
  min_dwell_s INTEGER,
  PRIMARY KEY (train_id, seq),
  CHECK (arr_ms IS NULL OR dep_ms IS NULL OR dep_ms >= arr_ms)
);
CREATE INDEX train_stop_station_time ON train_stop(station_id, dep_ms);

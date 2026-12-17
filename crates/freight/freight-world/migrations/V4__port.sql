-- 貨物拡張スキーマ v4（FT-212、F11 §3・F18）：港。
-- 位置・港名・種別・港域は同梱の下絵DB（underlay.sqlite の port 表）から取り込み、変更しない（AC-F18-2）。
-- 有効・無効、能力の倍率、ふ頭と取扱品目（terminals_json）はプレイヤーが調整できる（FPRT-012）。
CREATE TABLE f_port (
  id INTEGER PRIMARY KEY,
  code TEXT NOT NULL UNIQUE,            -- 港湾コード
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('strategic','hub','major','local')),
  lon REAL NOT NULL, lat REAL NOT NULL,
  area_json TEXT,                       -- 港域（GeoJSON、なければ半径 1.5 km の円とみなす）
  mooring_m INTEGER NOT NULL DEFAULT 0, -- 係留施設延長 [m]
  enabled INTEGER NOT NULL,
  capacity_factor REAL NOT NULL DEFAULT 1.0 CHECK (capacity_factor > 0),
  terminals_json TEXT                   -- 調整したふ頭（NULL は既定値）
);

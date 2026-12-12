-- 共通スキーマ v4：車両（10章 §4.5、T-301・T-302・T-307、CR-01・CR-04）
-- 10章からの省略：uuid 列、所属基地（駅は M3 の後半）、検査日。
-- 追加：電化・軌間・連結器・積載（貨物）・引張力の曲線・牽引定数、編成（車両個体の順序付きリスト）。
CREATE TABLE vehicle_type (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  category TEXT NOT NULL CHECK (category IN ('emu','dmu','loco','coach','wagon','high_speed')),
  max_speed_kmh REAL NOT NULL CHECK (max_speed_kmh > 0),
  cars INTEGER NOT NULL CHECK (cars >= 1),
  car_length_m REAL NOT NULL CHECK (car_length_m > 0),
  empty_mass_t REAL NOT NULL CHECK (empty_mass_t > 0),
  capacity INTEGER NOT NULL DEFAULT 0,
  mass_per_pax_kg REAL NOT NULL DEFAULT 55,
  max_payload_t REAL NOT NULL DEFAULT 0,
  gamma REAL NOT NULL,
  res_a REAL NOT NULL, res_b REAL NOT NULL, res_c REAL NOT NULL,
  tunnel_factor REAL NOT NULL DEFAULT 1.7,
  traction TEXT NOT NULL CHECK (traction IN ('none','accel','force')),
  emergency_decel REAL NOT NULL,
  gauges TEXT NOT NULL,            -- '1067' | '1435' | '1067,1435'
  power TEXT NOT NULL DEFAULT '',  -- 'dc1500,ac20000_50' など（線路の電化と同じ表現）
  diesel INTEGER NOT NULL DEFAULT 0,
  dead_sections TEXT NOT NULL DEFAULT '',
  coupler TEXT NOT NULL
);
-- 性能曲線（accel：km/h/s、decel：km/h/s、force：kN）。seq は形式の中で通し番号（種類ごとに速度の順）
CREATE TABLE perf_curve (
  vehicle_type_id INTEGER NOT NULL REFERENCES vehicle_type(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('accel','decel','force')),
  v_kmh REAL NOT NULL, value REAL NOT NULL,
  PRIMARY KEY (vehicle_type_id, seq)
);
-- 牽引定数（機関車、F06 §4.1）
CREATE TABLE tonnage_rating (
  vehicle_type_id INTEGER NOT NULL REFERENCES vehicle_type(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  grade_permil REAL NOT NULL, tonnes REAL NOT NULL,
  PRIMARY KEY (vehicle_type_id, seq)
);
-- 車両個体（VEH-014）。形式を消すには先に個体を消す
CREATE TABLE unit_instance (
  id INTEGER PRIMARY KEY,
  code TEXT NOT NULL,
  vehicle_type_id INTEGER NOT NULL REFERENCES vehicle_type(id),
  odometer_km REAL NOT NULL DEFAULT 0
);
CREATE INDEX unit_instance_type ON unit_instance(vehicle_type_id);
-- 編成（CR-01）：position 0 が先頭。1つの個体は高々1つの編成に入る（並べ替えの途中で一時的に重なるので、
-- UNIQUE 制約ではなくサービス側で検査する）
CREATE TABLE consist (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL
);
CREATE TABLE consist_slot (
  consist_id INTEGER NOT NULL REFERENCES consist(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  unit_id INTEGER NOT NULL REFERENCES unit_instance(id),
  reversed INTEGER NOT NULL DEFAULT 0,
  load_t REAL NOT NULL DEFAULT 0 CHECK (load_t >= 0),
  PRIMARY KEY (consist_id, position)
);
CREATE INDEX consist_slot_unit ON consist_slot(unit_id);

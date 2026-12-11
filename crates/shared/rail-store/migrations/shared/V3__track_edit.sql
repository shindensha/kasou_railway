-- 共通スキーマ v3：線路の編集（M2 の仕上げ）
-- 平面交差（ダイヤモンドクロッシング、T-109）：直進で通り抜ける2組の線路
CREATE TABLE crossing (
  node_id INTEGER PRIMARY KEY REFERENCES node(id) ON DELETE CASCADE,
  pair1_a INTEGER NOT NULL REFERENCES segment(id), pair1_b INTEGER NOT NULL REFERENCES segment(id),
  pair2_a INTEGER NOT NULL REFERENCES segment(id), pair2_b INTEGER NOT NULL REFERENCES segment(id)
);
-- 手動の速度制限（T-110）：線路の a 端からの距離の区間
CREATE TABLE speed_restriction (
  id INTEGER PRIMARY KEY,
  segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE,
  from_m REAL NOT NULL, to_m REAL NOT NULL,
  v_kmh REAL NOT NULL CHECK (v_kmh > 0),
  CHECK (to_m > from_m)
);
CREATE INDEX speed_restriction_segment ON speed_restriction(segment_id);
CREATE INDEX structure_span_segment ON structure_span(segment_id);

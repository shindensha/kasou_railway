-- 共通スキーマ v8：限界・軸重（CR-11、FWAG-011、FT-009）
-- 線路：建築限界（NULL は既定：標準、トンネルの区間は狭小）と許容軸重（NULL は線種の既定）。
-- 車両形式：外形の高さ・幅と1両の軸数。既存の形式の軸数は1両の重量から決める（今までの形式が
-- 既定の許容軸重を超えないように）。
ALTER TABLE segment ADD COLUMN clearance TEXT CHECK (clearance IN ('reduced','standard','large'));
ALTER TABLE segment ADD COLUMN max_axle_load_t REAL CHECK (max_axle_load_t > 0);
ALTER TABLE vehicle_type ADD COLUMN height_m REAL NOT NULL DEFAULT 3.8;
ALTER TABLE vehicle_type ADD COLUMN width_m REAL NOT NULL DEFAULT 2.95;
ALTER TABLE vehicle_type ADD COLUMN axles INTEGER NOT NULL DEFAULT 4;
UPDATE vehicle_type SET axles = CASE
  WHEN empty_mass_t / cars <= 64 THEN 4
  WHEN empty_mass_t / cars <= 96 THEN 6
  WHEN empty_mass_t / cars <= 128 THEN 8
  ELSE 12 END;

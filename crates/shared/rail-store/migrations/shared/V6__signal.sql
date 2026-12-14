-- 共通スキーマ v6：軌道回路の継目・信号機（10章 §4.4、T-207・T-208）
-- 10章からの変更：軌道回路（tvd・tvd_span）は保存せず、継目（tvd_joint）だけを保存して、継目で線路を
-- 区切った部分として毎回求める（どの位置もちょうど1つの軌道回路に属することが作り方で保証される）。
-- 手動/自動の別は auto_generated・pinned の代わりに origin（auto・pinned・removed）。removed は自動の
-- 要素を手動で消した印で、再生成で同じ所に置かないために残す。uuid は運行の段階で追加。
-- 進路（route）・閉塞方式（block_section_cfg）は T-209・T-211 で追加する。
CREATE TABLE tvd_joint (
  id INTEGER PRIMARY KEY,
  segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE,
  at_m REAL NOT NULL,
  origin TEXT NOT NULL CHECK (origin IN ('auto','pinned','removed'))
);
CREATE INDEX tvd_joint_segment ON tvd_joint(segment_id);
CREATE TABLE signal (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL CHECK (kind IN ('home','starting','block','distant','repeater','shunt')),
  segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE,
  at_m REAL NOT NULL,
  dir TEXT NOT NULL CHECK (dir IN ('ab','ba')),
  aspect_set TEXT NOT NULL CHECK (aspect_set IN ('3','4','5','6')),
  sight_m REAL,
  origin TEXT NOT NULL CHECK (origin IN ('auto','pinned','removed'))
);
CREATE INDEX signal_segment ON signal(segment_id);

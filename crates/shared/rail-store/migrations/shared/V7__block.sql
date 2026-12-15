-- 共通スキーマ v7：駅間区間の閉塞方式（04章 §8、T-211）
-- 駅間区間は線路網から毎回求める（分岐器のない一続きの線路で、駅の外が半分以上）。区間の目印は
-- 区間の線路のうち最も小さい ID（線路を分けても前の部分は元の ID のまま）。
-- 設定がない区間は既定（複線＝自動閉塞、単線＝単線自動閉塞）。
CREATE TABLE block_section_cfg (
  segment_id INTEGER PRIMARY KEY REFERENCES segment(id) ON DELETE CASCADE,
  method TEXT NOT NULL CHECK (method IN ('auto','single_auto','single_one','token','moving')),
  exchange_s REAL NOT NULL DEFAULT 30
);

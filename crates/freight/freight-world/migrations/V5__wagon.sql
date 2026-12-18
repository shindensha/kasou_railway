-- 貨物拡張スキーマ v5（FT-301、F06 §1）：貨車形式の貨物の項目と、貨車個体の状態。
-- 長さ・自重・最大積載・最高速度は共有の vehicle_type が持つ。ここは貨物に固有の項目だけ。
-- 共有の表への外部キーは張らない（形式・個体を消すときは、車両の編集が同じ操作でこの行も消す）。
CREATE TABLE f_wagon_type (
  vehicle_type_id INTEGER PRIMARY KEY,
  category TEXT NOT NULL CHECK (category IN ('tank','hopper','open','covered','flat','heavy','container')),
  spec_json TEXT NOT NULL              -- WagonSpec（積める品目・容積・デッキ長・危険物・突放・換算両数）
);
CREATE TABLE f_wagon (
  unit_id INTEGER PRIMARY KEY,
  status TEXT NOT NULL CHECK (status IN ('empty','loading','loaded','unloading','maintenance','reserved')),
  state_json TEXT NOT NULL             -- WagonState（常備駅・状態・置き場所・積荷）
);

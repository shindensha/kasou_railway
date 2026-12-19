-- 貨物拡張スキーマ v6（FT-302、F06 §2）：コンテナの形式と個体。
-- 個体の場所（コンテナ車の上・駅・拠点）は state_json に1か所だけ持つ（AC-F06-6）。
-- コンテナ車（共有の unit_instance）への外部キーは張らない（貨車を消すときは車両の編集が同じ操作で降ろす）。
CREATE TABLE f_container_type (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  spec_json TEXT NOT NULL              -- ContainerSpec（大きさ・種類・自重・最大積載・容積・品目・持ち主・危険物）
);
CREATE TABLE f_container (
  id INTEGER PRIMARY KEY,
  type_id INTEGER NOT NULL REFERENCES f_container_type(id),
  number TEXT NOT NULL UNIQUE,
  wagon_id INTEGER,                    -- 載っているコンテナ車（検索用。正は state_json）
  state_json TEXT NOT NULL             -- ContainerState（状態・場所・積荷）
);
CREATE INDEX f_container_wagon ON f_container(wagon_id);

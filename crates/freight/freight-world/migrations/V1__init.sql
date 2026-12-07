-- 貨物拡張スキーマ v1（F11 §3）。初回配布までは v1 を直接書き換えてよい。
-- 配布後の変更は必ず V2 以降の移行として追加する（T-902 互換性テスト）。
CREATE TABLE f_product (id TEXT PRIMARY KEY, json TEXT NOT NULL);   -- 品目定義（既定＋調整）
CREATE TABLE f_recipe (id TEXT PRIMARY KEY, json TEXT NOT NULL);    -- レシピ（FIND-010）

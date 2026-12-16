-- 貨物拡張スキーマ v2（FT-202、FIND-010）：品目・種類のプレイヤーの調整。
-- 既定値はアプリに同梱し（data/*.toml）、ここには調整した品目・種類だけを JSON で丸ごと持つ。
-- 行の差分で元に戻せるよう、整数の id と文字の key（品目・種類の ID）に分ける。
DROP TABLE f_product;
DROP TABLE f_recipe;
CREATE TABLE f_product (id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, json TEXT NOT NULL);
CREATE TABLE f_recipe (id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, json TEXT NOT NULL);

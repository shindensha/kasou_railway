# F11 データベース設計書

| 文書ID | FDS-11 | 関連要件 | FDB-001〜004, FSH-003, FDAT-009/010 |
|---|---|---|---|

## 1. ファイル

| ファイル | 内容 | 形式 |
|---|---|---|
| プロジェクト `*.krf` | 共通スキーマ（線路・駅・信号・ダイヤ…、創造鉄路 10章）＋貨物拡張スキーマ | SQLite、`application_id='KRF1'`（CR-09） |
| 下絵DB `underlay.sqlite` | 工業用地・工場敷地等の輪郭と種類候補（F03 §5）、港データ（F18 §2：`port` テーブル）。アプリに同梱、読取専用。社名は含まない | SQLite、`application_id='KRFU'` |
| 自動保存・バックアップ | 創造鉄路と同じ方式（10章 §6） | |

地図タイルはキャッシュしない（創造鉄路 OI-02 の決定）。下絵DBは地図タイルではなく同梱データ。

## 2. 版

- `user_version` は使わず、`schema_versions(component TEXT PRIMARY KEY, version INTEGER)` に `shared` と `freight` の2行を持つ（CR-09）。移行は共通→貨物の順に1版ずつ。
- 工場は採用時に形と面積をセーブ側にコピーするため、下絵DBが更新されても既存のセーブは変わらない（差分の取り込みは不要）。採用元の `underlay_key` は記録のみ。

## 3. 貨物拡張スキーマ（抜粋）

```sql
-- 産業（プレイヤーが配置した工場・倉庫・拠点）
CREATE TABLE f_site (
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL,                 -- factory | warehouse | mine | quarry | power | oil_depot | city | external（港は f_port）
  recipe_id TEXT REFERENCES f_recipe(id),  -- 種類（FDAT-005）
  name TEXT NOT NULL,                 -- プレイヤーが付けた名前（既定は種類名＋番号）
  lon REAL, lat REAL, area_m2 REAL, geom BLOB,   -- 採用時に下絵からコピー、または手描き
  origin TEXT NOT NULL CHECK (origin IN ('underlay','drawn','starter','scenario')),
  underlay_key TEXT, underlay_version TEXT,      -- 採用元（記録のみ）
  capacity_factor REAL NOT NULL DEFAULT 1.0,     -- 倍率（F03 §4）
  storage_floors INTEGER NOT NULL DEFAULT 1, population INTEGER,   -- 倉庫の階数、消費地の人口
  active INTEGER NOT NULL DEFAULT 1   -- 操業停止イベント等
);
CREATE TABLE f_site_product (site_id INTEGER REFERENCES f_site(id) ON DELETE CASCADE, product TEXT, role TEXT, share REAL, PRIMARY KEY(site_id, product, role));
CREATE TABLE f_product (id TEXT PRIMARY KEY, json TEXT NOT NULL);           -- 品目定義（既定＋調整）
CREATE TABLE f_recipe (id TEXT PRIMARY KEY, json TEXT NOT NULL);            -- レシピ（FIND-010）
CREATE TABLE f_site_state (site_id INTEGER PRIMARY KEY REFERENCES f_site(id), day INTEGER NOT NULL, state_blob BLOB NOT NULL); -- 在庫・バッチ
CREATE TABLE f_trade (id INTEGER PRIMARY KEY, supplier INTEGER REFERENCES f_site(id), consumer INTEGER REFERENCES f_site(id), product TEXT, share REAL, since_day INTEGER);

-- 港（F18）。位置・種別は同梱データからコピーし変更不可、ふ頭・取扱はプレイヤーが調整可
CREATE TABLE f_port (id INTEGER PRIMARY KEY, port_key TEXT NOT NULL UNIQUE, name TEXT NOT NULL, kind TEXT NOT NULL,
  lon REAL NOT NULL, lat REAL NOT NULL, area_geom BLOB, enabled INTEGER NOT NULL, capacity_factor REAL NOT NULL DEFAULT 1.0);
CREATE TABLE f_port_terminal (id INTEGER PRIMARY KEY, port_id INTEGER REFERENCES f_port(id) ON DELETE CASCADE, kind TEXT NOT NULL,
  storage_capacity REAL, handling_rate REAL, gate_rate REAL, free_time_days INTEGER, stock_json TEXT);
CREATE TABLE f_port_trade (terminal_id INTEGER REFERENCES f_port_terminal(id) ON DELETE CASCADE, product TEXT, direction TEXT CHECK (direction IN ('import','export')),
  monthly_t REAL, ship_lot REAL, lead_time_days INTEGER, schedule_json TEXT, PRIMARY KEY(terminal_id, product, direction));
CREATE TABLE f_ship_call (id INTEGER PRIMARY KEY, terminal_id INTEGER REFERENCES f_port_terminal(id), direction TEXT, product TEXT,
  qty REAL, eta_ms INTEGER, cutoff_ms INTEGER, state TEXT);

-- 駅と工場の結び付け
CREATE TABLE f_loading_spot (id INTEGER PRIMARY KEY, segment_id INTEGER REFERENCES segment(id), from_m REAL, to_m REAL, site_id INTEGER REFERENCES f_site(id), products TEXT, max_cars INTEGER, rate_t_h REAL, setup_min INTEGER, hours TEXT);
CREATE TABLE f_container_platform (id INTEGER PRIMARY KEY, station_id INTEGER REFERENCES station(id), es INTEGER, stock_slots INTEGER, gate_rate INTEGER, hours TEXT, equipment_json TEXT);
CREATE TABLE f_platform_track (platform_id INTEGER REFERENCES f_container_platform(id) ON DELETE CASCADE, segment_id INTEGER REFERENCES segment(id), from_m REAL, to_m REAL);
CREATE TABLE f_truck_pool (station_id INTEGER PRIMARY KEY REFERENCES station(id), trucks INTEGER, hours TEXT, radius_km REAL);

-- 車両（形式・個体）。CR-01 の共通 vehicle_instance を継承
CREATE TABLE f_wagon_type (id INTEGER PRIMARY KEY, uuid TEXT UNIQUE, json TEXT NOT NULL);
CREATE TABLE f_container_type (id INTEGER PRIMARY KEY, uuid TEXT UNIQUE, json TEXT NOT NULL);
CREATE TABLE f_loco_type (id INTEGER PRIMARY KEY, uuid TEXT UNIQUE, json TEXT NOT NULL);
CREATE TABLE f_wagon (id INTEGER PRIMARY KEY, uuid TEXT UNIQUE, type_id INTEGER REFERENCES f_wagon_type(id), number TEXT, home_station INTEGER, odometer_km REAL, status TEXT);
CREATE TABLE f_container (id INTEGER PRIMARY KEY, uuid TEXT UNIQUE, type_id INTEGER REFERENCES f_container_type(id), number TEXT, status TEXT);
CREATE TABLE f_location (            -- 貨車・コンテナの現在位置（常にちょうど1行：不変条件）
  object_kind TEXT NOT NULL CHECK (object_kind IN ('wagon','container','loco')), object_id INTEGER NOT NULL,
  loc_kind TEXT NOT NULL, consist_id INTEGER, position INTEGER, segment_id INTEGER, offset_m REAL,
  wagon_id INTEGER, slot INTEGER, platform_id INTEGER, stock_slot INTEGER, site_id INTEGER, truck_station INTEGER,
  PRIMARY KEY (object_kind, object_id)
);

-- 貨物
CREATE TABLE f_lot (
  id INTEGER PRIMARY KEY, product TEXT, kg INTEGER, from_site INTEGER, to_site INTEGER,
  created_ms INTEGER, due_ms INTEGER, mode TEXT, state TEXT, carrier_kind TEXT, carrier_id INTEGER
);
CREATE TABLE f_lot_event (lot_id INTEGER REFERENCES f_lot(id) ON DELETE CASCADE, seq INTEGER, at_ms INTEGER, state TEXT, station_id INTEGER, train_id INTEGER, PRIMARY KEY(lot_id, seq));
CREATE TABLE f_reservation (id INTEGER PRIMARY KEY, lot_id INTEGER, train_id INTEGER, from_station INTEGER, to_station INTEGER, units REAL, firm INTEGER, expires_ms INTEGER);

-- 入換（CR-03 の共通 shunt_job を参照）と解結
CREATE TABLE f_consist_change (id INTEGER PRIMARY KEY, train_id INTEGER REFERENCES train(id) ON DELETE CASCADE, station_id INTEGER, detach_json TEXT, attach_json TEXT, time_s INTEGER);

-- 評価・ミッション
CREATE TABLE f_kpi_daily (day INTEGER, scope TEXT, key TEXT, value REAL, PRIMARY KEY(day, scope, key));
CREATE TABLE f_mission (id INTEGER PRIMARY KEY, kind TEXT, json TEXT NOT NULL, state TEXT, result_json TEXT);
```

## 4. 長期運行のデータ量対策

- ロットの履歴（`f_lot_event`）は、納品後 N日（既定90日）経過したら日次集計（`f_kpi_daily`）に畳み、明細を削除（設定で保持可）。
- シミュのスナップショットは日付境界ごと＋5分ごと（直近1日分のみ）。

## 5. 受け入れ条件

| ID | 条件 |
|---|---|
| AC-F11-1 | 貨車・コンテナの位置が常にちょうど1か所（`f_location` の一意性と参照整合の検査） |
| AC-F11-2 | 下絵DBを差し替えても既存セーブの工場の形・面積が変わらない |
| AC-F11-3 | 創造鉄路のファイルを貨物アプリで開こうとすると拒否される（逆も） |
| AC-F11-4 | 90日運行後もファイルサイズが目標（F16）以内 |

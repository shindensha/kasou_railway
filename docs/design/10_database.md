# 10 データベース設計書

| 文書ID | DES-10 | 関連要件 | DAT-001〜008, SEC-001/002, SIM-006/016〜018, NFR-003 |
|---|---|---|---|

---

## 1. ファイル構成

| ファイル | 場所（既定） | 形式 | 内容 |
|---|---|---|---|
| プロジェクト `*.krw` | ユーザーの「ドキュメント\kasou_railway\」または任意 | SQLite 3（WAL） | 線路・駅・信号・車両・ダイヤ・運用・シナリオ・運行履歴 |
| タイルキャッシュ `tilecache.sqlite` | `%LOCALAPPDATA%\kasou_railway\` | SQLite | 地図・標高タイル（**セーブと分離**：DAT-002） |
| 自動保存 `autosave\<project_uuid>\*.krw` | `%LOCALAPPDATA%\kasou_railway\` | SQLite | 自動保存世代 |
| バックアップ `backup\<project_uuid>\*.krw` | 同上（設定で変更可） | SQLite | 世代バックアップ |
| 共有パッケージ `*.krwpkg` | 任意 | ZIP（manifest.json ＋ data.krw ＋ LICENSE.txt） | エクスポート（SIM-016/017） |
| CSV | 任意 | UTF-8（BOM付き） | 時刻表・車両・運用の部分入出力 |
| 設定 `settings.json` | `%APPDATA%\kasou_railway\` | JSON | アプリ設定（キー割当・表示・キャッシュ上限） |

---

## 2. SQLite 設定

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;      -- 自動保存は FULL で別接続
PRAGMA foreign_keys = ON;
PRAGMA application_id = 0x4B525731;  -- 'KRW1'（他アプリのDBと区別）
PRAGMA user_version = <schema_version>;
```

- 接続はRust側の `svc-writer` スレッドが1本だけ書き込み、読み取りは読取専用接続のプール。
- 保存は「明示保存」＝WALのチェックポイント＋`project_meta.saved_at` 更新。編集はメモリ上の `World` が正本で、コマンド適用ごとにDBへ書く（トランザクション単位＝1コマンド）。

---

## 3. ID とキーの規約

- 主キー：`INTEGER PRIMARY KEY`（rowid）。
- 外部へ出すための安定ID：`uuid TEXT UNIQUE NOT NULL`（UUIDv7）。エクスポート・インポート時の対応付けに使う。
- 削除：参照されるエンティティは `ON DELETE RESTRICT`（列車が参照している駅は消せない → UIで影響を表示）。従属データは `CASCADE`。
- 時刻：`INTEGER`（ミリ秒）。距離：`REAL`（m）。座標：経度・緯度 `REAL`（WGS84/JGD2011相当、度）。
- 列挙：`TEXT` + `CHECK`（可読性とマイグレーション容易性のため）。
- 大きな配列（線形サンプル、プロファイル）：`BLOB`（リトルエンディアン f32/f64 配列、先頭にヘッダ `{magic, version, count}`）。

---

## 4. スキーマ（v1）

### 4.1 メタ・設定

```sql
CREATE TABLE project_meta (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  uuid TEXT NOT NULL, name TEXT NOT NULL, created_at INTEGER NOT NULL, saved_at INTEGER,
  app_version TEXT NOT NULL, schema_version INTEGER NOT NULL,
  terrain_provider TEXT NOT NULL DEFAULT 'gsi-jp',
  reality TEXT NOT NULL CHECK (reality IN ('simple','standard','expert')),
  track_standard TEXT NOT NULL,               -- 規格プリセット
  relaxed_constraints INTEGER NOT NULL DEFAULT 0,
  construction_cost_mode INTEGER NOT NULL DEFAULT 0,
  day_boundary_ms INTEGER NOT NULL DEFAULT 10800000,
  attribution_json TEXT NOT NULL              -- 使用データの出典・加工の記録
);
CREATE TABLE settings_kv (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);  -- 余裕率、最適化重み、制約値など
```

### 4.2 線路網

```sql
CREATE TABLE node (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('end','joint','switch','crossing','buffer','boundary')),
  lon REAL NOT NULL, lat REAL NOT NULL, z_rail REAL,
  station_id INTEGER REFERENCES station(id) ON DELETE SET NULL
);
CREATE TABLE segment (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL,
  node_a INTEGER NOT NULL REFERENCES node(id), node_b INTEGER NOT NULL REFERENCES node(id),
  length_m REAL NOT NULL,
  track_class TEXT NOT NULL CHECK (track_class IN ('main','submain','siding','stabling','depot','headshunt')),
  gauges TEXT NOT NULL,                       -- '1067' | '1435' | '1067,1435'
  electrification TEXT NOT NULL,              -- 'none' | 'dc1500' | 'ac20k50' | 'ac20k60' | 'ac25k60' | 'dc750' ...
  max_speed_kmh INTEGER, parent_segment INTEGER REFERENCES segment(id),  -- 複線の並行線の親
  offset_m REAL,                               -- 親からのオフセット
  pinned INTEGER NOT NULL DEFAULT 0,
  CHECK (node_a <> node_b)
);
CREATE TABLE h_ip (                           -- 平面線形の交点
  segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  lon REAL NOT NULL, lat REAL NOT NULL, radius_m REAL, radius_mode TEXT NOT NULL CHECK (radius_mode IN ('auto','manual')),
  transition_len_m REAL, cant_mm REAL,
  PRIMARY KEY (segment_id, seq)
);
CREATE TABLE h_elements_cache (segment_id INTEGER PRIMARY KEY REFERENCES segment(id) ON DELETE CASCADE, blob BLOB NOT NULL, hash TEXT NOT NULL);
CREATE TABLE v_ip (                           -- 縦断の変化点
  segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  s_m REAL NOT NULL, z_m REAL NOT NULL, rv_m REAL, locked INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (segment_id, seq)
);
CREATE TABLE ground_profile (                 -- 地表標高サンプル（加工データ）
  segment_id INTEGER PRIMARY KEY REFERENCES segment(id) ON DELETE CASCADE,
  step_m REAL NOT NULL, samples BLOB NOT NULL,   -- f32 配列、NaN=無効
  source TEXT NOT NULL, fetched_at INTEGER NOT NULL
);
CREATE TABLE structure_span (
  id INTEGER PRIMARY KEY, segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE,
  from_m REAL NOT NULL, to_m REAL NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('grade','embankment','cutting','viaduct','bridge','tunnel','ramp')),
  manual INTEGER NOT NULL DEFAULT 0, CHECK (to_m > from_m)
);
CREATE TABLE speed_restriction (               -- 手動の恒久速度制限
  id INTEGER PRIMARY KEY, segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE,
  from_m REAL NOT NULL, to_m REAL NOT NULL, kmh INTEGER NOT NULL, dir TEXT CHECK (dir IN ('ab','ba','both'))
);
CREATE TABLE switch (
  node_id INTEGER PRIMARY KEY REFERENCES node(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, number INTEGER, hand TEXT, lead_len_m REAL,
  leg_toe INTEGER NOT NULL REFERENCES segment(id), leg_normal INTEGER NOT NULL REFERENCES segment(id),
  leg_reverse INTEGER REFERENCES segment(id),
  speed_diverge_kmh INTEGER NOT NULL, speed_straight_kmh INTEGER, throw_time_s REAL NOT NULL DEFAULT 6.0
);
CREATE TABLE line (id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, name TEXT NOT NULL, color TEXT, km_origin_m REAL NOT NULL DEFAULT 0);
CREATE TABLE line_segment (
  line_id INTEGER NOT NULL REFERENCES line(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  segment_id INTEGER NOT NULL REFERENCES segment(id), dir TEXT NOT NULL CHECK (dir IN ('ab','ba')),
  km_jump_m REAL NOT NULL DEFAULT 0, PRIMARY KEY (line_id, seq)
);
CREATE TABLE dead_section (id INTEGER PRIMARY KEY, segment_id INTEGER NOT NULL REFERENCES segment(id) ON DELETE CASCADE, from_m REAL, to_m REAL, kind TEXT);
```

### 4.3 駅・基地

```sql
CREATE TABLE station (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, name TEXT NOT NULL, short_name TEXT,
  kind TEXT NOT NULL CHECK (kind IN ('passenger','freight','signalbox','junction','depot')),
  area_geojson TEXT NOT NULL, min_dwell_s INTEGER NOT NULL DEFAULT 20, turnback_s INTEGER NOT NULL DEFAULT 120,
  relief_point INTEGER NOT NULL DEFAULT 0, break_allowed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE platform_face (
  id INTEGER PRIMARY KEY, station_id INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
  number TEXT NOT NULL, platform_group TEXT, segment_id INTEGER NOT NULL REFERENCES segment(id),
  from_m REAL NOT NULL, to_m REAL NOT NULL, side TEXT NOT NULL CHECK (side IN ('left','right')),
  effective_len_m REAL NOT NULL, stop_point_ab_m REAL, stop_point_ba_m REAL
);
CREATE TABLE track_role (
  id INTEGER PRIMARY KEY, station_id INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
  segment_id INTEGER NOT NULL REFERENCES segment(id), from_m REAL, to_m REAL,
  class TEXT NOT NULL, tags TEXT NOT NULL DEFAULT ''    -- 'through,refuge,turnback,depot_access'
);
CREATE TABLE schematic_layout (                -- 配線図の模式座標
  station_id INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
  element_kind TEXT NOT NULL, element_id INTEGER NOT NULL, x REAL NOT NULL, y REAL NOT NULL, extra_json TEXT,
  PRIMARY KEY (station_id, element_kind, element_id)
);
CREATE TABLE stabling_track (
  id INTEGER PRIMARY KEY, station_id INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
  segment_id INTEGER NOT NULL REFERENCES segment(id), effective_len_m REAL NOT NULL,
  access_end TEXT NOT NULL CHECK (access_end IN ('a','b','both')), purpose TEXT NOT NULL DEFAULT 'stabling'
);
```

### 4.4 信号・連動

```sql
CREATE TABLE tvd (id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, name TEXT, pinned INTEGER NOT NULL DEFAULT 0);
CREATE TABLE tvd_span (tvd_id INTEGER NOT NULL REFERENCES tvd(id) ON DELETE CASCADE, segment_id INTEGER NOT NULL REFERENCES segment(id), from_m REAL NOT NULL, to_m REAL NOT NULL);
CREATE TABLE signal (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, name TEXT,
  kind TEXT NOT NULL, segment_id INTEGER NOT NULL REFERENCES segment(id), at_m REAL NOT NULL,
  dir TEXT NOT NULL CHECK (dir IN ('ab','ba')), aspect_set TEXT NOT NULL, sight_m REAL,
  auto_generated INTEGER NOT NULL, pinned INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE route (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, entry_signal INTEGER NOT NULL REFERENCES signal(id) ON DELETE CASCADE,
  exit_signal INTEGER REFERENCES signal(id) ON DELETE CASCADE, kind TEXT NOT NULL, speed_kmh INTEGER NOT NULL,
  release TEXT NOT NULL, approach_lock_s INTEGER NOT NULL, path_blob BLOB NOT NULL,
  auto_generated INTEGER NOT NULL, pinned INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE route_tvd (route_id INTEGER NOT NULL REFERENCES route(id) ON DELETE CASCADE, seq INTEGER NOT NULL, tvd_id INTEGER NOT NULL REFERENCES tvd(id), is_overlap INTEGER NOT NULL, PRIMARY KEY(route_id, seq));
CREATE TABLE route_point (route_id INTEGER NOT NULL REFERENCES route(id) ON DELETE CASCADE, switch_node INTEGER NOT NULL REFERENCES switch(node_id), pos TEXT NOT NULL CHECK (pos IN ('normal','reverse')), is_flank INTEGER NOT NULL, PRIMARY KEY(route_id, switch_node, is_flank));
CREATE TABLE route_conflict (a INTEGER NOT NULL REFERENCES route(id) ON DELETE CASCADE, b INTEGER NOT NULL REFERENCES route(id) ON DELETE CASCADE, reason TEXT NOT NULL, PRIMARY KEY(a,b), CHECK (a < b));
CREATE TABLE block_section_cfg (               -- 駅間ごとの閉塞方式
  id INTEGER PRIMARY KEY, from_station INTEGER NOT NULL REFERENCES station(id), to_station INTEGER NOT NULL REFERENCES station(id),
  system TEXT NOT NULL CHECK (system IN ('abs','single_abs','single_one_block','token','moving_block')),
  params_json TEXT NOT NULL DEFAULT '{}'
);
```

### 4.5 車両

```sql
CREATE TABLE vehicle_type (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, name TEXT NOT NULL,
  category TEXT NOT NULL, max_speed_kmh REAL NOT NULL, unit_cars INTEGER NOT NULL, car_len_m REAL NOT NULL,
  mass_empty_t REAL NOT NULL, capacity INTEGER, mass_per_pax_kg REAL NOT NULL DEFAULT 55, gamma REAL NOT NULL,
  res_a REAL NOT NULL, res_b REAL NOT NULL, res_c REAL NOT NULL, tunnel_factor REAL NOT NULL DEFAULT 1.7,
  brake_service REAL NOT NULL, brake_emergency REAL NOT NULL,
  gauges TEXT NOT NULL, power TEXT NOT NULL, tilt TEXT NOT NULL DEFAULT 'none', tilt_cd_mm REAL NOT NULL DEFAULT 0,
  turnback_min_s INTEGER NOT NULL DEFAULT 120, couplable_with TEXT NOT NULL DEFAULT ''
);
CREATE TABLE perf_curve (
  vehicle_type_id INTEGER NOT NULL REFERENCES vehicle_type(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('accel','decel')), seq INTEGER NOT NULL,
  v_kmh REAL NOT NULL, a_kmhps REAL NOT NULL, PRIMARY KEY (vehicle_type_id, kind, seq)
);
CREATE TABLE unit_instance (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, code TEXT NOT NULL, vehicle_type_id INTEGER NOT NULL REFERENCES vehicle_type(id),
  home_depot INTEGER REFERENCES station(id), odometer_km REAL NOT NULL DEFAULT 0, last_inspection_json TEXT
);
```

### 4.6 ダイヤ

```sql
CREATE TABLE day_type (id INTEGER PRIMARY KEY, name TEXT NOT NULL, mask_bit INTEGER NOT NULL UNIQUE);
CREATE TABLE service_kind (id INTEGER PRIMARY KEY, name TEXT NOT NULL, color TEXT NOT NULL, line_style TEXT NOT NULL, priority REAL NOT NULL, default_stop_rule TEXT);
CREATE TABLE timetable_version (                -- ダイヤの版（SIM-004/006）
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, created_at INTEGER NOT NULL, parent_id INTEGER REFERENCES timetable_version(id),
  is_active INTEGER NOT NULL DEFAULT 0, note TEXT
);
CREATE TABLE pattern (
  id INTEGER PRIMARY KEY, version_id INTEGER NOT NULL REFERENCES timetable_version(id) ON DELETE CASCADE,
  name TEXT NOT NULL, template_json TEXT NOT NULL, bands_json TEXT NOT NULL, numbering_json TEXT NOT NULL, day_mask INTEGER NOT NULL
);
CREATE TABLE train (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, version_id INTEGER NOT NULL REFERENCES timetable_version(id) ON DELETE CASCADE,
  number TEXT NOT NULL, kind_id INTEGER NOT NULL REFERENCES service_kind(id), name TEXT, day_mask INTEGER NOT NULL,
  consist_json TEXT NOT NULL, via_json TEXT NOT NULL, margin_json TEXT NOT NULL,
  pattern_id INTEGER REFERENCES pattern(id) ON DELETE SET NULL, pattern_seq INTEGER, overridden TEXT NOT NULL DEFAULT '',
  priority REAL, no_auto INTEGER NOT NULL DEFAULT 0, is_deadhead INTEGER NOT NULL DEFAULT 0, generated_by TEXT,
  UNIQUE (version_id, number, day_mask)
);
CREATE INDEX train_pattern ON train(pattern_id);
CREATE TABLE train_stop (
  train_id INTEGER NOT NULL REFERENCES train(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  station_id INTEGER NOT NULL REFERENCES station(id),
  kind TEXT NOT NULL CHECK (kind IN ('origin','stop','pass','opstop','terminus')),
  arr_ms INTEGER, dep_ms INTEGER, track_face_id INTEGER REFERENCES platform_face(id), track_segment INTEGER REFERENCES segment(id),
  track_pinned INTEGER NOT NULL DEFAULT 0, time_pinned INTEGER NOT NULL DEFAULT 0, min_dwell_s INTEGER,
  PRIMARY KEY (train_id, seq), CHECK (arr_ms IS NULL OR dep_ms IS NULL OR dep_ms >= arr_ms)
);
CREATE INDEX train_stop_station_time ON train_stop(station_id, dep_ms);
CREATE TABLE coupling_event (
  id INTEGER PRIMARY KEY, train_id INTEGER NOT NULL REFERENCES train(id) ON DELETE CASCADE, station_id INTEGER NOT NULL REFERENCES station(id),
  kind TEXT NOT NULL CHECK (kind IN ('couple','decouple')), other_train_id INTEGER REFERENCES train(id), part_json TEXT NOT NULL
);
CREATE TABLE run_cache (key_hash TEXT PRIMARY KEY, result_blob BLOB NOT NULL, created_at INTEGER NOT NULL);  -- 再計算可能（削除してよい）
```

### 4.7 運用・乗務員

```sql
CREATE TABLE vehicle_duty (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, version_id INTEGER NOT NULL REFERENCES timetable_version(id) ON DELETE CASCADE,
  code TEXT NOT NULL, day_type_id INTEGER NOT NULL REFERENCES day_type(id), vehicle_type_id INTEGER NOT NULL REFERENCES vehicle_type(id),
  cars INTEGER NOT NULL, start_json TEXT NOT NULL, end_json TEXT NOT NULL, next_duty_id INTEGER REFERENCES vehicle_duty(id),
  locked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE duty_item (
  duty_id INTEGER NOT NULL REFERENCES vehicle_duty(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('service','deadhead','couple','decouple','turnback','stable','inspection')),
  train_id INTEGER REFERENCES train(id) ON DELETE SET NULL, station_id INTEGER REFERENCES station(id),
  from_ms INTEGER, to_ms INTEGER, detail_json TEXT, PRIMARY KEY (duty_id, seq)
);
CREATE TABLE unit_assignment (date_key TEXT NOT NULL, duty_id INTEGER NOT NULL REFERENCES vehicle_duty(id) ON DELETE CASCADE, unit_id INTEGER NOT NULL REFERENCES unit_instance(id), PRIMARY KEY(date_key, duty_id));
CREATE TABLE crew_rules (id INTEGER PRIMARY KEY CHECK (id=1), json TEXT NOT NULL);
CREATE TABLE crew_duty (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, version_id INTEGER NOT NULL REFERENCES timetable_version(id) ON DELETE CASCADE,
  code TEXT NOT NULL, role TEXT NOT NULL CHECK (role IN ('driver','conductor')), depot_station INTEGER NOT NULL REFERENCES station(id),
  day_type_id INTEGER NOT NULL REFERENCES day_type(id), sign_on_ms INTEGER NOT NULL, sign_off_ms INTEGER NOT NULL, locked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE crew_piece (
  crew_duty_id INTEGER NOT NULL REFERENCES crew_duty(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('work','ride','break','walk')), train_id INTEGER REFERENCES train(id),
  from_station INTEGER REFERENCES station(id), to_station INTEGER REFERENCES station(id), from_ms INTEGER NOT NULL, to_ms INTEGER NOT NULL,
  PRIMARY KEY (crew_duty_id, seq)
);
```

### 4.8 シナリオ・需要・運行履歴

```sql
CREATE TABLE scenario (id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, name TEXT NOT NULL, seed INTEGER NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, objectives_json TEXT NOT NULL, events_json TEXT NOT NULL, dispatch_area_json TEXT);
CREATE TABLE demand_model (id INTEGER PRIMARY KEY, kind TEXT NOT NULL, params_json TEXT NOT NULL);
CREATE TABLE demand_station (station_id INTEGER PRIMARY KEY REFERENCES station(id) ON DELETE CASCADE, generation REAL NOT NULL, attraction REAL NOT NULL, hourly_profile_json TEXT);
CREATE TABLE sim_run (
  id INTEGER PRIMARY KEY, uuid TEXT UNIQUE NOT NULL, scenario_id INTEGER REFERENCES scenario(id), version_id INTEGER REFERENCES timetable_version(id),
  started_at INTEGER NOT NULL, app_version TEXT NOT NULL, seed INTEGER NOT NULL, input_hash TEXT NOT NULL, result_json TEXT, log_hash TEXT
);
CREATE TABLE sim_command_log (run_id INTEGER NOT NULL REFERENCES sim_run(id) ON DELETE CASCADE, seq INTEGER NOT NULL, at_ms INTEGER NOT NULL, actor TEXT NOT NULL, cmd_json TEXT NOT NULL, result TEXT NOT NULL, PRIMARY KEY(run_id, seq));
CREATE TABLE sim_event_log (run_id INTEGER NOT NULL REFERENCES sim_run(id) ON DELETE CASCADE, seq INTEGER NOT NULL, at_ms INTEGER NOT NULL, kind TEXT NOT NULL, data_json TEXT NOT NULL, PRIMARY KEY(run_id, seq));
CREATE TABLE sim_actual (run_id INTEGER NOT NULL REFERENCES sim_run(id) ON DELETE CASCADE, train_id INTEGER NOT NULL, station_id INTEGER NOT NULL, arr_ms INTEGER, dep_ms INTEGER, track_segment INTEGER, PRIMARY KEY(run_id, train_id, station_id, arr_ms));
CREATE TABLE sim_snapshot (run_id INTEGER NOT NULL REFERENCES sim_run(id) ON DELETE CASCADE, at_ms INTEGER NOT NULL, state_blob BLOB NOT NULL, PRIMARY KEY(run_id, at_ms));  -- zstd圧縮
```

### 4.9 履歴（Undo・版）

```sql
CREATE TABLE command_history (               -- 永続Undo（再起動後もUndo可能。上限 既定1,000件）
  seq INTEGER PRIMARY KEY, at INTEGER NOT NULL, kind TEXT NOT NULL, forward_json TEXT NOT NULL, inverse_json TEXT NOT NULL, group_id INTEGER
);
CREATE TABLE migration_log (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL, app_version TEXT NOT NULL);
```

### 4.10 ER 概要

```mermaid
erDiagram
  node ||--o{ segment : "a/b"
  segment ||--o{ h_ip : has
  segment ||--o{ v_ip : has
  segment ||--o{ structure_span : has
  node ||--o| switch : is
  station ||--o{ platform_face : has
  station ||--o{ stabling_track : has
  tvd ||--o{ tvd_span : covers
  signal ||--o{ route : entry
  route ||--o{ route_tvd : uses
  route ||--o{ route_point : sets
  vehicle_type ||--o{ perf_curve : has
  vehicle_type ||--o{ unit_instance : instance
  timetable_version ||--o{ train : contains
  timetable_version ||--o{ pattern : contains
  pattern ||--o{ train : generates
  train ||--o{ train_stop : stops
  station ||--o{ train_stop : at
  timetable_version ||--o{ vehicle_duty : contains
  vehicle_duty ||--o{ duty_item : items
  train ||--o{ duty_item : served
  crew_duty ||--o{ crew_piece : pieces
  scenario ||--o{ sim_run : runs
  sim_run ||--o{ sim_command_log : logs
```

---

## 5. バージョン管理と移行（DAT-006, DAT-007, NFR-003）

- `PRAGMA user_version` ＝ スキーマ版（整数、v1から）。`project_meta.app_version` は作成アプリ版。
- 移行は `crates/rail-store/migrations/V{n}__{name}.sql` ＋ 必要に応じRust関数（データ変換）。**前方専用**（ダウングレード不可）。
- 開く手順：

```text
open(path):
  1. application_id を確認（違えば「本ゲームのファイルではありません」）
  2. integrity_check（quick_check）。失敗 → §6 の復旧へ
  3. v = user_version
     v == CURRENT → そのまま開く
     v <  CURRENT → 「古い版です。変換して開きます（元のファイルはバックアップされます）」→ バックアップ作成 → 1版ずつ移行（各版をトランザクションで）→ migration_log に記録
     v >  CURRENT → 読取専用でも開かない（「新しい版のアプリで作成されたファイルです」）
```

- **互換性テスト**：各リリースで代表プロジェクトを `fixtures/compat/v{n}.krw` として保存し、以後の全版でCIが開けることを確認（T-902）。

---

## 6. 自動保存・バックアップ・破損対策（DAT-004, DAT-005, DAT-008）

| 機能 | 仕様 |
|---|---|
| 自動保存 | 既定5分ごと（設定1〜60分）と、指令モード開始前・大規模な自動生成の採用前。SQLite オンラインバックアップAPIで `autosave\` に書き出し（本体ファイルをロックしない）。世代 5 |
| バックアップ | 明示保存時に前回版を `backup\` へ。日次・週次の世代（既定 日次7・週次4） |
| 書き込み中断対策 | WAL＋トランザクション。アプリ異常終了時は次回起動で WAL を回復し、最終コマンドまで戻る |
| 破損検知 | 開くときに `quick_check`、保存後に定期的に `integrity_check`（アイドル時） |
| 復旧 | ①最新の自動保存 ②バックアップ世代の一覧から選択 ③`.recover` 相当でテーブル単位に救出し新DBへ（失敗した行は報告） |
| 派生データ | `run_cache` 等は消しても再計算できる。破損時は再生成 |

---

## 7. インポート・エクスポートと検証（DAT-003, SIM-016, SIM-017, SEC-001, SEC-002）

### 7.1 共有パッケージ `.krwpkg`

```json
{
  "format": "kasou_railway.package", "format_version": 1,
  "app_version": "0.9.0", "schema_version": 7,
  "content": ["network","stations","signalling","vehicles","timetable","rosters","scenario"],
  "title": "架空〇〇線", "author": "（任意）", "license": "（作者が選択：CC BY 4.0 等）",
  "attribution": ["出典：国土地理院（地理院タイル）", "地理院タイル（標高タイル）を加工して作成"],
  "sha256": { "data.krw": "…" }
}
```

- 部分エクスポート（例：車両形式だけ、ダイヤ版だけ）は `content` で指定。
- タイル画像は含めない（[03](03_map_track.md) §2.5）。

### 7.2 取り込み時の検証パイプライン

```text
import(pkg):
  1. ZIP検査：エントリ数 ≤ 16、合計展開サイズ ≤ 1GB、パス要素に '..' や絶対パスなし（Zip Slip 対策）、圧縮率上限（Zip爆弾対策）
  2. manifest.json を厳格スキーマで検証（未知フィールド拒否）、sha256 照合
  3. data.krw を一時フォルダへ展開し、読取専用で開く → application_id / integrity_check / schema_version
  4. sqlite_master を検査：許可リスト外のテーブル・トリガ・ビュー・仮想テーブルがあれば拒否
  5. 行単位で読み、Rust のドメイン型に変換（範囲・参照整合性・列挙値・文字列長を検証）
  6. 取り込み先で UUID を再割当（衝突回避）し、1トランザクションで書き込み
  7. 取り込みレポート（件数・警告・除外行）を表示
```

- 取り込んだデータは「データ」としてのみ扱い、コード実行・式評価・外部参照（URL・ファイルパス）を一切行わない（SEC-002）。
- CSV：列名固定、型検査、行数上限、文字コード（UTF-8/Shift_JIS 自動判定は行わず UTF-8 のみ。Shift_JIS は明示選択時のみ）。

## 8. 受け入れ条件

| ID | 条件 |
|---|---|
| AC-10-1 | 新規作成→保存→再読込でドメインモデルのハッシュが一致 |
| AC-10-2 | 旧版フィクスチャが全て最新版で開け、移行前のバックアップが残る |
| AC-10-3 | 新しい版のファイルを開こうとすると明確に拒否される |
| AC-10-4 | 書き込み中に強制終了（テストでプロセスkill）しても、再起動後に最後に確定したコマンドまで復旧 |
| AC-10-5 | 不正なパッケージ（Zip Slip、トリガ入りDB、巨大値、壊れたDB）を取り込んでも異常終了せず、理由を表示 |
| AC-10-6 | タイルキャッシュを削除してもプロジェクトは開ける（地図は再取得） |

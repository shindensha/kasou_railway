-- 共通スキーマ v1（創造鉄路 10章 §4.1 の project_meta を CR-09 に合わせて調整）
-- 版は PRAGMA user_version ではなく schema_versions に部品ごとに持つ（F11 §2）。
CREATE TABLE project_meta (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  uuid TEXT NOT NULL,
  name TEXT NOT NULL,
  product TEXT NOT NULL,                 -- 'freight' | 'passenger'
  created_at INTEGER NOT NULL,           -- UNIX ミリ秒
  saved_at INTEGER,
  app_version TEXT NOT NULL,             -- 作成したアプリの版
  seed INTEGER NOT NULL,                 -- シナリオのシード（決定論的乱数の根）
  terrain_provider TEXT NOT NULL DEFAULT 'gsi-jp',
  reality TEXT NOT NULL DEFAULT 'standard' CHECK (reality IN ('simple','standard','expert')),
  track_standard TEXT NOT NULL DEFAULT 'jp-narrow-1067'
);

CREATE TABLE settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL                    -- JSON
);

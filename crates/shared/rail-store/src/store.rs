use crate::error::StoreError;
use crate::profile::{app_id_to_tag, known_file_kind, Profile};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const BOOTSTRAP_SQL: &str = "
CREATE TABLE schema_versions (
  component TEXT PRIMARY KEY,
  version INTEGER NOT NULL
);
CREATE TABLE migration_log (
  id INTEGER PRIMARY KEY,
  component TEXT NOT NULL,
  from_version INTEGER NOT NULL,
  to_version INTEGER NOT NULL,
  applied_at INTEGER NOT NULL,
  app_version TEXT NOT NULL
);";

/// 新規プロジェクトの情報。
#[derive(Debug, Clone)]
pub struct NewProject {
    pub uuid: String,
    pub name: String,
    pub seed: u64,
    pub now_ms: i64,
}

/// `project_meta` の内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub uuid: String,
    pub name: String,
    pub product: String,
    pub created_at: i64,
    pub saved_at: Option<i64>,
    pub app_version: String,
    pub seed: u64,
}

/// オープン時に行ったことの報告。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OpenReport {
    /// (部品, 移行前の版, 移行後の版)
    pub migrated: Vec<(String, u32, u32)>,
    /// 移行前に作ったバックアップ
    pub backup: Option<PathBuf>,
}

/// 開いているプロジェクト。書き込みは1本の接続だけが行う（10章 §2）。
pub struct Store {
    conn: Connection,
    profile: Profile,
    path: PathBuf,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("path", &self.path)
            .field("product", &self.profile.product)
            .finish()
    }
}

fn apply_pragmas(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

impl Store {
    /// 新規作成。既にファイルがあればエラー（上書きしない）。
    pub fn create(path: &Path, profile: Profile, p: NewProject) -> Result<Store, StoreError> {
        profile.validate()?;
        if path.exists() {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("既に存在します: {}", path.display()),
            )));
        }
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.pragma_update(None, "application_id", profile.application_id())?;
        apply_pragmas(&conn)?;
        {
            let tx = conn.transaction()?;
            tx.execute_batch(BOOTSTRAP_SQL)?;
            for c in &profile.components {
                for m in c.migrations {
                    tx.execute_batch(m.sql).map_err(|e| StoreError::Migration {
                        component: c.name.to_string(),
                        to: m.version,
                        source: e,
                    })?;
                }
                tx.execute(
                    "INSERT INTO schema_versions(component, version) VALUES (?1, ?2)",
                    params![c.name, c.current_version()],
                )?;
            }
            tx.execute(
                "INSERT INTO project_meta(id, uuid, name, product, created_at, app_version, seed)
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    p.uuid,
                    p.name,
                    profile.product,
                    p.now_ms,
                    profile.app_version,
                    p.seed as i64
                ],
            )?;
            tx.commit()?;
        }
        Ok(Store {
            conn,
            profile,
            path: path.to_path_buf(),
        })
    }

    /// 既存のファイルを開く。必要なら移行する（移行前にバックアップを作る）。
    ///
    /// `backup_dir` が `None` のときはファイルと同じフォルダにバックアップを置く。
    pub fn open(
        path: &Path,
        profile: Profile,
        now_ms: i64,
        backup_dir: Option<&Path>,
    ) -> Result<(Store, OpenReport), StoreError> {
        profile.validate()?;
        if !path.is_file() {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("ファイルがありません: {}", path.display()),
            )));
        }
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;

        // 1. application_id
        let app_id: i32 = match conn.pragma_query_value(None, "application_id", |r| r.get(0)) {
            Ok(v) => v,
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::NotADatabase => {
                return Err(StoreError::NotOurFile {
                    found: "SQLite ではないファイル".into(),
                })
            }
            Err(e) => return Err(e.into()),
        };
        if app_id != profile.application_id() {
            return Err(match known_file_kind(app_id) {
                Some(kind) => StoreError::OtherProduct { kind },
                None => StoreError::NotOurFile {
                    found: app_id_to_tag(app_id),
                },
            });
        }

        // 2. 整合性
        let qc: String = conn.pragma_query_value(None, "quick_check", |r| r.get(0))?;
        if qc != "ok" {
            return Err(StoreError::Corrupt(qc));
        }

        // 3. 版（書き込みを伴う PRAGMA 変更より前に検査し、拒否時はファイルに触れない）
        let has_versions: bool = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_versions'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !has_versions {
            return Err(StoreError::MissingComponent("schema_versions".into()));
        }
        let mut plan: Vec<(usize, u32)> = Vec::new();
        for (i, c) in profile.components.iter().enumerate() {
            let v: Option<u32> = conn
                .query_row(
                    "SELECT version FROM schema_versions WHERE component=?1",
                    [c.name],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(v) = v else {
                return Err(StoreError::MissingComponent(c.name.to_string()));
            };
            let cur = c.current_version();
            if v > cur {
                return Err(StoreError::TooNew {
                    component: c.name.to_string(),
                    file: v,
                    supported: cur,
                });
            }
            if v < cur {
                plan.push((i, v));
            }
        }
        let product: Option<String> = conn
            .query_row("SELECT product FROM project_meta WHERE id=1", [], |r| r.get(0))
            .optional()?;
        match product.as_deref() {
            Some(p) if p == profile.product => {}
            Some(_) => {
                return Err(StoreError::Corrupt(
                    "project_meta.product が application_id と一致しません".into(),
                ))
            }
            None => return Err(StoreError::MissingComponent("project_meta".into())),
        }

        // すべての検査を通過してから WAL・外部キー等を有効化する
        apply_pragmas(&conn)?;

        let mut report = OpenReport::default();
        if !plan.is_empty() {
            // 4. バックアップ（オンラインバックアップAPIで一貫したコピーを作る）
            let dir = backup_dir.map(Path::to_path_buf).unwrap_or_else(|| {
                path.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
            });
            std::fs::create_dir_all(&dir)?;
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("project");
            let bak = dir.join(format!("{stem}.before-upgrade-{now_ms}.{}", profile.extension));
            conn.backup(rusqlite::MAIN_DB, &bak, None)?;
            report.backup = Some(bak);

            // 5. 移行（全体を1トランザクションにし、途中で失敗したら元のまま）
            let tx = conn.transaction()?;
            for (i, from) in plan {
                let c = profile.components[i];
                for m in c.migrations.iter().filter(|m| m.version > from) {
                    tx.execute_batch(m.sql).map_err(|e| StoreError::Migration {
                        component: c.name.to_string(),
                        to: m.version,
                        source: e,
                    })?;
                    tx.execute(
                        "UPDATE schema_versions SET version=?2 WHERE component=?1",
                        params![c.name, m.version],
                    )?;
                    tx.execute(
                        "INSERT INTO migration_log(component, from_version, to_version, applied_at, app_version)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![c.name, m.version - 1, m.version, now_ms, profile.app_version],
                    )?;
                }
                report
                    .migrated
                    .push((c.name.to_string(), from, c.current_version()));
            }
            tx.commit()?;
            tracing::info!(migrated = ?report.migrated, "スキーマを移行しました");
        }
        Ok((
            Store {
                conn,
                profile,
                path: path.to_path_buf(),
            },
            report,
        ))
    }

    pub fn meta(&self) -> Result<ProjectMeta, StoreError> {
        Ok(self.conn.query_row(
            "SELECT uuid, name, product, created_at, saved_at, app_version, seed FROM project_meta WHERE id=1",
            [],
            |r| {
                Ok(ProjectMeta {
                    uuid: r.get(0)?,
                    name: r.get(1)?,
                    product: r.get(2)?,
                    created_at: r.get(3)?,
                    saved_at: r.get(4)?,
                    app_version: r.get(5)?,
                    seed: r.get::<_, i64>(6)? as u64,
                })
            },
        )?)
    }

    /// 部品ごとの版（部品名順）。
    pub fn schema_versions(&self) -> Result<Vec<(String, u32)>, StoreError> {
        let mut st = self
            .conn
            .prepare("SELECT component, version FROM schema_versions ORDER BY component")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 明示保存：保存時刻を記録し、WAL を本体に書き戻す。
    pub fn save(&self, now_ms: i64) -> Result<(), StoreError> {
        self.conn
            .execute("UPDATE project_meta SET saved_at=?1 WHERE id=1", [now_ms])?;
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    /// 内容のハッシュ（`project_meta` の保存時刻・移行記録は除く）。
    pub fn content_hash(&self) -> Result<String, StoreError> {
        Ok(crate::dump::content_hash(
            &self.conn,
            &["migration_log", "project_meta"],
        )?)
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }
    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// 接続を閉じる（WAL を書き戻してから）。
    pub fn close(self) -> Result<(), StoreError> {
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        self.conn.close().map_err(|(_, e)| StoreError::Sqlite(e))
    }
}

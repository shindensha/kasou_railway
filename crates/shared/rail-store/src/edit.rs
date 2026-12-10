//! 行単位の編集コマンド（元に戻せる）。線路網などの編集をプロジェクトファイルに書き込む共通の仕組み。
//!
//! [`RowEdit`] は行の追加・変更・削除の列を1つのトランザクションで適用し、元の行を記録した逆操作を返す。
//! 外部キーの検査はトランザクションの終わりまで遅らせる（`PRAGMA defer_foreign_keys`）ので、変更の順序で
//! 失敗しない。既存の行の変更は UPDATE で行い、`ON DELETE CASCADE` で子の行が消えないようにする。
//!
//! 表名と列名はコードの定数だけを使う（英小文字と `_` だけを許す）。値は JSON の null・数・文字列。
//!
//! trace: T-111, T-112, T-116

use crate::Store;
use rail_core::command::{BoxedCommand, Command};
use rail_core::{DomainError, ErrorCode};
use rusqlite::types::{Value, ValueRef};
use serde_json::{Map, Value as Json};

/// 1行の変更。`row` が None なら削除。キーの列は `row` にも含めること。
#[derive(Debug, Clone, PartialEq)]
pub struct RowChange {
    pub table: &'static str,
    pub key: Vec<(&'static str, i64)>,
    pub row: Option<Map<String, Json>>,
}

/// 行の変更の列（1回の「元に戻す」の単位）。
#[derive(Debug, Clone, PartialEq)]
pub struct RowEdit {
    pub label: String,
    pub changes: Vec<RowChange>,
}

fn err(e: impl std::fmt::Display) -> DomainError {
    DomainError::new(
        ErrorCode::new("DB", 20),
        "プロジェクトファイルへの書き込みに失敗しました",
    )
    .with_detail(e.to_string())
}

fn ident_ok(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
}

fn to_sql(v: &Json) -> Result<Value, DomainError> {
    Ok(match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Integer(i64::from(*b)),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Integer(i),
            None => Value::Real(n.as_f64().ok_or_else(|| err("数値を表せません"))?),
        },
        Json::String(s) => Value::Text(s.clone()),
        Json::Array(_) | Json::Object(_) => Value::Text(v.to_string()),
    })
}

fn from_sql(v: ValueRef<'_>) -> Json {
    match v {
        ValueRef::Null => Json::Null,
        ValueRef::Integer(i) => Json::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        ValueRef::Text(t) => Json::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Json::String(format!("blob:{}", b.len())),
    }
}

fn where_clause(key: &[(&'static str, i64)]) -> String {
    key.iter()
        .enumerate()
        .map(|(i, (c, _))| format!("{c} = ?{}", i + 1))
        .collect::<Vec<_>>()
        .join(" AND ")
}

impl RowEdit {
    pub fn new(label: impl Into<String>, changes: Vec<RowChange>) -> Self {
        Self {
            label: label.into(),
            changes,
        }
    }

    fn check(&self) -> Result<(), DomainError> {
        for c in &self.changes {
            let names = std::iter::once(c.table)
                .chain(c.key.iter().map(|k| k.0))
                .chain(c.row.iter().flat_map(|r| r.keys().map(String::as_str)));
            for n in names {
                if !ident_ok(n) {
                    return Err(err(format!("表名・列名が正しくありません：{n}")));
                }
            }
            if c.key.is_empty() {
                return Err(err("キーがありません"));
            }
        }
        Ok(())
    }
}

impl Command<Store> for RowEdit {
    fn kind(&self) -> &'static str {
        "store.row_edit"
    }
    fn label_ja(&self) -> String {
        self.label.clone()
    }

    fn apply(&self, s: &mut Store) -> Result<BoxedCommand<Store>, DomainError> {
        self.check()?;
        let tx = s.conn_mut().transaction().map_err(err)?;
        tx.execute_batch("PRAGMA defer_foreign_keys = ON;").map_err(err)?;
        let mut inverse = Vec::with_capacity(self.changes.len());
        for c in &self.changes {
            let wh = where_clause(&c.key);
            let keyvals: Vec<Value> = c.key.iter().map(|k| Value::Integer(k.1)).collect();
            // 元の行
            let old: Option<Map<String, Json>> = {
                let mut st = tx
                    .prepare(&format!("SELECT * FROM {} WHERE {wh}", c.table))
                    .map_err(err)?;
                let cols: Vec<String> = st.column_names().iter().map(|x| x.to_string()).collect();
                let mut rows = st
                    .query(rusqlite::params_from_iter(keyvals.iter()))
                    .map_err(err)?;
                match rows.next().map_err(err)? {
                    Some(r) => {
                        let mut m = Map::new();
                        for (i, name) in cols.iter().enumerate() {
                            m.insert(name.clone(), from_sql(r.get_ref(i).map_err(err)?));
                        }
                        Some(m)
                    }
                    None => None,
                }
            };
            match (&old, &c.row) {
                (_, None) => {
                    tx.execute(
                        &format!("DELETE FROM {} WHERE {wh}", c.table),
                        rusqlite::params_from_iter(keyvals.iter()),
                    )
                    .map_err(err)?;
                }
                (None, Some(row)) => {
                    let cols: Vec<&str> = row.keys().map(String::as_str).collect();
                    let ph: Vec<String> = (1..=cols.len()).map(|i| format!("?{i}")).collect();
                    let vals: Vec<Value> = row.values().map(to_sql).collect::<Result<_, _>>()?;
                    tx.execute(
                        &format!(
                            "INSERT INTO {} ({}) VALUES ({})",
                            c.table,
                            cols.join(", "),
                            ph.join(", ")
                        ),
                        rusqlite::params_from_iter(vals.iter()),
                    )
                    .map_err(err)?;
                }
                (Some(_), Some(row)) => {
                    let n = c.key.len();
                    let sets: Vec<String> = row
                        .keys()
                        .enumerate()
                        .map(|(i, k)| format!("{k} = ?{}", n + i + 1))
                        .collect();
                    let mut vals = keyvals.clone();
                    for v in row.values() {
                        vals.push(to_sql(v)?);
                    }
                    tx.execute(
                        &format!("UPDATE {} SET {} WHERE {wh}", c.table, sets.join(", ")),
                        rusqlite::params_from_iter(vals.iter()),
                    )
                    .map_err(err)?;
                }
            }
            inverse.push(RowChange {
                table: c.table,
                key: c.key.clone(),
                row: old,
            });
        }
        tx.commit().map_err(err)?;
        inverse.reverse();
        Ok(Box::new(RowEdit {
            label: self.label.clone(),
            changes: inverse,
        }))
    }

    fn serialize(&self) -> Json {
        serde_json::json!({
            "kind": "store.row_edit",
            "label": self.label,
            "changes": self.changes.iter().map(|c| serde_json::json!({
                "table": c.table,
                "key": c.key.iter().map(|(k, v)| serde_json::json!([k, v])).collect::<Vec<_>>(),
                "row": c.row,
            })).collect::<Vec<_>>(),
        })
    }
}

/// `serde_json::json!` の object から [`Map`] を取り出す補助。object でなければ空。
pub fn row(v: Json) -> Map<String, Json> {
    match v {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

/// プロジェクト設定（`settings` 表、値は JSON）を変える。`value` が None なら消す。元に戻せる。
#[derive(Debug, Clone, PartialEq)]
pub struct SetSetting {
    pub key: String,
    pub value: Option<Json>,
    pub label: String,
}

impl Command<Store> for SetSetting {
    fn kind(&self) -> &'static str {
        "store.set_setting"
    }
    fn label_ja(&self) -> String {
        self.label.clone()
    }
    fn apply(&self, s: &mut Store) -> Result<BoxedCommand<Store>, DomainError> {
        let old = get_setting(s, &self.key)?;
        let tx = s.conn_mut().transaction().map_err(err)?;
        match &self.value {
            Some(v) => tx
                .execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    rusqlite::params![self.key, v.to_string()],
                )
                .map_err(err)?,
            None => tx.execute("DELETE FROM settings WHERE key = ?1", [&self.key]).map_err(err)?,
        };
        tx.commit().map_err(err)?;
        Ok(Box::new(SetSetting {
            key: self.key.clone(),
            value: old,
            label: self.label.clone(),
        }))
    }
    fn serialize(&self) -> Json {
        serde_json::json!({"kind": "store.set_setting", "key": self.key, "value": self.value, "label": self.label})
    }
}

/// プロジェクト設定を読む（なければ None）。
pub fn get_setting(s: &Store, key: &str) -> Result<Option<Json>, DomainError> {
    use rusqlite::OptionalExtension;
    let v: Option<String> = s
        .conn()
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .optional()
        .map_err(err)?;
    v.map(|t| serde_json::from_str(&t).map_err(err)).transpose()
}

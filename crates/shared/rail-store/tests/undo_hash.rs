//! T-011 受け入れ：任意操作列を Undo で全部戻すと DB ハッシュが初期と一致する（プロパティテスト）。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;
use rail_core::command::{Batch, BoxedCommand, Command, History};
use rail_core::{DomainError, ErrorCode};
use rail_store::{shared_component, Component, Migration, NewProject, Profile, Store};
use rusqlite::{params, OptionalExtension};

static KV: &[Migration] = &[Migration {
    version: 1,
    name: "kv",
    sql: "CREATE TABLE kv(k TEXT PRIMARY KEY, v INTEGER NOT NULL);
          CREATE TABLE seq(id INTEGER PRIMARY KEY, label TEXT NOT NULL);",
}];

fn profile() -> Profile {
    Profile {
        product: "freight",
        app_tag: "KRF1",
        extension: "krf",
        app_version: "t",
        components: vec![
            shared_component(),
            Component {
                name: "freight",
                migrations: KV,
            },
        ],
    }
}

/// kv に値を設定する（None で削除）。1コマンド＝1トランザクション。
struct SetKv {
    k: String,
    v: Option<i64>,
}

impl Command<Store> for SetKv {
    fn kind(&self) -> &'static str {
        "test.set_kv"
    }
    fn label_ja(&self) -> String {
        format!("{} の変更", self.k)
    }
    fn apply(&self, s: &mut Store) -> Result<BoxedCommand<Store>, DomainError> {
        let map =
            |e: rusqlite::Error| DomainError::new(ErrorCode::new("TST", 1), "DB").with_detail(e.to_string());
        let tx = s.conn_mut().transaction().map_err(map)?;
        let old: Option<i64> = tx
            .query_row("SELECT v FROM kv WHERE k=?1", [&self.k], |r| r.get(0))
            .optional()
            .map_err(map)?;
        match self.v {
            Some(v) => tx.execute(
                "INSERT INTO kv(k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
                params![self.k, v],
            ),
            None => tx.execute("DELETE FROM kv WHERE k=?1", [&self.k]),
        }
        .map_err(map)?;
        tx.commit().map_err(map)?;
        Ok(Box::new(SetKv {
            k: self.k.clone(),
            v: old,
        }))
    }
    fn serialize(&self) -> serde_json::Value {
        serde_json::json!({"k": self.k, "v": self.v})
    }
}

/// seq に行を追加／削除する（rowid の再利用まで含めて元に戻ることを確かめる）。
enum Seq {
    Add { id: Option<i64>, label: String },
    Remove { id: i64 },
}

impl Command<Store> for Seq {
    fn kind(&self) -> &'static str {
        "test.seq"
    }
    fn label_ja(&self) -> String {
        "行の操作".into()
    }
    fn apply(&self, s: &mut Store) -> Result<BoxedCommand<Store>, DomainError> {
        let map =
            |e: rusqlite::Error| DomainError::new(ErrorCode::new("TST", 2), "DB").with_detail(e.to_string());
        let c = s.conn_mut();
        match self {
            Seq::Add { id, label } => {
                c.execute("INSERT INTO seq(id, label) VALUES (?1, ?2)", params![id, label])
                    .map_err(map)?;
                Ok(Box::new(Seq::Remove {
                    id: c.last_insert_rowid(),
                }))
            }
            Seq::Remove { id } => {
                let label: String = c
                    .query_row("SELECT label FROM seq WHERE id=?1", [id], |r| r.get(0))
                    .map_err(map)?;
                c.execute("DELETE FROM seq WHERE id=?1", [id]).map_err(map)?;
                Ok(Box::new(Seq::Add { id: Some(*id), label }))
            }
        }
    }
    fn serialize(&self) -> serde_json::Value {
        serde_json::json!("seq")
    }
}

#[derive(Debug, Clone)]
enum Op {
    Set(u8, i64),
    Del(u8),
    Add(String),
    Group(Vec<(u8, i64)>),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0u8..6, -100i64..100).prop_map(|(k, v)| Op::Set(k, v)),
        (0u8..6).prop_map(Op::Del),
        "[あ-ん]{1,4}".prop_map(Op::Add),
        prop::collection::vec((0u8..6, -100i64..100), 1..4).prop_map(Op::Group),
    ]
}

fn to_cmd(o: &Op) -> BoxedCommand<Store> {
    match o {
        Op::Set(k, v) => Box::new(SetKv {
            k: format!("k{k}"),
            v: Some(*v),
        }),
        Op::Del(k) => Box::new(SetKv {
            k: format!("k{k}"),
            v: None,
        }),
        Op::Add(l) => Box::new(Seq::Add {
            id: None,
            label: l.clone(),
        }),
        Op::Group(items) => Box::new(Batch::new(
            "まとめて変更",
            items
                .iter()
                .map(|(k, v)| {
                    Box::new(SetKv {
                        k: format!("k{k}"),
                        v: Some(*v),
                    }) as BoxedCommand<Store>
                })
                .collect(),
        )),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn undo_all_restores_db_hash(ops in prop::collection::vec(op(), 0..40)) {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("u.krf");
        let mut s = Store::create(&f, profile(), NewProject { uuid: "u".into(), name: "u".into(), seed: 1, now_ms: 0 }).unwrap();
        // 初期状態に少しデータを入れておく
        s.conn().execute_batch("INSERT INTO kv VALUES ('k0', 7); INSERT INTO seq(label) VALUES ('初期');").unwrap();
        let initial = s.content_hash().unwrap();
        let mut h: History<Store> = History::with_limit(10_000);
        for o in &ops {
            // 削除対象がない Del も成功する（逆操作は「無し→無し」）
            h.execute(&mut s, to_cmd(o)).unwrap();
        }
        let after = s.content_hash().unwrap();
        while h.can_undo() {
            h.undo(&mut s).unwrap();
        }
        prop_assert_eq!(s.content_hash().unwrap(), initial);
        while h.can_redo() {
            h.redo(&mut s).unwrap();
        }
        prop_assert_eq!(s.content_hash().unwrap(), after);
    }
}

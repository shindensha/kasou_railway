//! T-006 受け入れ：空DB作成→v1→v2移行、未知の新版の拒否、誤ったファイルの拒否。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rail_store::{shared_component, Component, Migration, NewProject, Profile, Store, StoreError};
use std::path::Path;

static EXT_V1: &[Migration] = &[Migration {
    version: 1,
    name: "init",
    sql: "CREATE TABLE ext_item(id INTEGER PRIMARY KEY, name TEXT NOT NULL);",
}];
static EXT_V2: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: "CREATE TABLE ext_item(id INTEGER PRIMARY KEY, name TEXT NOT NULL);",
    },
    Migration {
        version: 2,
        name: "add_len",
        sql: "ALTER TABLE ext_item ADD COLUMN name_len INTEGER NOT NULL DEFAULT 0;
              UPDATE ext_item SET name_len = length(name);",
    },
];
static EXT_V2_BAD: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: "CREATE TABLE ext_item(id INTEGER PRIMARY KEY, name TEXT NOT NULL);",
    },
    Migration {
        version: 2,
        name: "broken",
        sql: "ALTER TABLE ext_item ADD COLUMN x INTEGER; THIS IS NOT SQL;",
    },
];

fn profile(tag: &'static str, ext: &'static [Migration]) -> Profile {
    Profile {
        product: "freight",
        app_tag: tag,
        extension: "krf",
        app_version: "0.1.0-test",
        components: vec![
            shared_component(),
            Component {
                name: "freight",
                migrations: ext,
            },
        ],
    }
}

fn new_project() -> NewProject {
    NewProject {
        uuid: "0190f0e0-0000-7000-8000-000000000001".into(),
        name: "試験".into(),
        seed: 42,
        now_ms: 1_800_000_000_000,
    }
}

fn versions_of(path: &Path, p: Profile) -> Vec<(String, u32)> {
    let (s, _) = Store::open(path, p, 0, None).unwrap();
    s.schema_versions().unwrap()
}

#[test]
fn create_then_open() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.krf");
    let s = Store::create(&f, profile("KRF1", EXT_V2), new_project()).unwrap();
    s.close().unwrap();
    assert!(
        Store::create(&f, profile("KRF1", EXT_V2), new_project()).is_err(),
        "既存ファイルを上書きしない"
    );
    let (s, rep) = Store::open(&f, profile("KRF1", EXT_V2), 1, None).unwrap();
    assert!(rep.migrated.is_empty() && rep.backup.is_none());
    let m = s.meta().unwrap();
    assert_eq!(
        (m.name.as_str(), m.product.as_str(), m.seed),
        ("試験", "freight", 42)
    );
    assert_eq!(
        s.schema_versions().unwrap(),
        vec![("freight".into(), 2), ("shared".into(), 2)]
    );
    s.save(1_800_000_000_500).unwrap();
    assert_eq!(s.meta().unwrap().saved_at, Some(1_800_000_000_500));
}

#[test]
fn migrate_v1_to_v2_with_backup() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("old.krf");
    let s = Store::create(&f, profile("KRF1", EXT_V1), new_project()).unwrap();
    s.conn()
        .execute("INSERT INTO ext_item(name) VALUES ('コンテナ')", [])
        .unwrap();
    s.close().unwrap();

    let bdir = dir.path().join("backup");
    let (s, rep) = Store::open(&f, profile("KRF1", EXT_V2), 777, Some(&bdir)).unwrap();
    assert_eq!(rep.migrated, vec![("freight".to_string(), 1, 2)]);
    let bak = rep.backup.clone().unwrap();
    assert!(bak.starts_with(&bdir) && bak.is_file());
    let len: i64 = s
        .conn()
        .query_row("SELECT name_len FROM ext_item", [], |r| r.get(0))
        .unwrap();
    assert_eq!(len, 4);
    let logs: i64 = s
        .conn()
        .query_row("SELECT count(*) FROM migration_log WHERE to_version=2", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(logs, 1);
    s.close().unwrap();
    // バックアップは旧版のまま開ける
    assert_eq!(
        versions_of(&bak, profile("KRF1", EXT_V1)),
        vec![("freight".into(), 1), ("shared".into(), 2)]
    );
}

#[test]
fn refuse_newer_file_without_touching_it() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("new.krf");
    Store::create(&f, profile("KRF1", EXT_V2), new_project())
        .unwrap()
        .close()
        .unwrap();
    let before = std::fs::read(&f).unwrap();
    match Store::open(&f, profile("KRF1", EXT_V1), 0, None) {
        Err(StoreError::TooNew {
            component,
            file,
            supported,
        }) => {
            assert_eq!((component.as_str(), file, supported), ("freight", 2, 1));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read(&f).unwrap(), before, "拒否したファイルは変更しない");

    // 非 WAL（DELETE モード）の新版ファイルでも、拒否時にヘッダや -wal が作られないこと
    {
        let c = rusqlite::Connection::open(&f).unwrap();
        c.pragma_update(None, "journal_mode", "DELETE").unwrap();
        let mode: String = c.pragma_query_value(None, "journal_mode", |r| r.get(0)).unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "delete");
    }
    let before_delete = std::fs::read(&f).unwrap();
    let r = Store::open(&f, profile("KRF1", EXT_V1), 0, None);
    assert!(
        matches!(
            r,
            Err(StoreError::TooNew {
                file: 2,
                supported: 1,
                ..
            })
        ),
        "{r:?}"
    );
    assert_eq!(
        std::fs::read(&f).unwrap(),
        before_delete,
        "非 WAL の新版ファイルも拒否時に変更しない"
    );
    assert!(!dir.path().join("new.krf-wal").exists());

    let e = StoreError::TooNew {
        component: "freight".into(),
        file: 2,
        supported: 1,
    }
    .to_domain();
    assert_eq!(e.code.to_string(), "E-DAT-004");
}

#[test]
fn failed_migration_leaves_file_at_old_version() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("x.krf");
    Store::create(&f, profile("KRF1", EXT_V1), new_project())
        .unwrap()
        .close()
        .unwrap();
    let r = Store::open(&f, profile("KRF1", EXT_V2_BAD), 0, Some(dir.path()));
    assert!(matches!(r, Err(StoreError::Migration { to: 2, .. })), "{r:?}");
    assert_eq!(
        versions_of(&f, profile("KRF1", EXT_V1)),
        vec![("freight".into(), 1), ("shared".into(), 2)]
    );
}

#[test]
fn refuse_foreign_files() {
    let dir = tempfile::tempdir().unwrap();
    // 別製品（創造鉄路）のファイル
    let p = dir.path().join("p.krw");
    Store::create(&p, profile("KRW1", EXT_V2), new_project())
        .unwrap()
        .close()
        .unwrap();
    match Store::open(&p, profile("KRF1", EXT_V2), 0, None) {
        Err(StoreError::OtherProduct { kind }) => assert_eq!(kind, "創造鉄路のプロジェクト"),
        other => panic!("{other:?}"),
    }
    // SQLite ではないファイル
    let t = dir.path().join("t.krf");
    std::fs::write(&t, "これはテキストです。".repeat(100)).unwrap();
    assert!(matches!(
        Store::open(&t, profile("KRF1", EXT_V2), 0, None),
        Err(StoreError::NotOurFile { .. })
    ));
    // 他アプリの SQLite
    let o = dir.path().join("o.sqlite");
    rusqlite::Connection::open(&o)
        .unwrap()
        .execute_batch("CREATE TABLE a(x);")
        .unwrap();
    assert!(matches!(
        Store::open(&o, profile("KRF1", EXT_V2), 0, None),
        Err(StoreError::NotOurFile { .. })
    ));
    // 無いファイル
    assert!(matches!(
        Store::open(&dir.path().join("none.krf"), profile("KRF1", EXT_V2), 0, None),
        Err(StoreError::Io(_))
    ));
}

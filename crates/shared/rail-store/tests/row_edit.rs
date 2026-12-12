//! 行単位の編集コマンド（T-111・T-112・T-116）と線路網の表（共通スキーマ v2）。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rail_core::command::{Command, History};
use rail_store::edit::{row, RowChange, RowEdit};
use rail_store::{shared_component, NewProject, Profile, Store};
use serde_json::json;

fn profile() -> Profile {
    Profile {
        product: "freight",
        app_tag: "KRF1",
        extension: "krf",
        app_version: "t",
        components: vec![shared_component()],
    }
}

fn store(dir: &tempfile::TempDir) -> Store {
    Store::create(
        &dir.path().join("a.krf"),
        profile(),
        NewProject {
            name: "t".into(),
            seed: 1,
            now_ms: 0,
            uuid: "u".into(),
        },
    )
    .unwrap()
}

fn node(id: i64, kind: &str) -> RowChange {
    RowChange {
        table: "node",
        key: vec![("id", id)],
        row: Some(row(json!({"id": id, "kind": kind, "lon": 139.0, "lat": 35.0}))),
    }
}

fn seg(id: i64, a: i64, b: i64, len: f64) -> RowChange {
    RowChange {
        table: "segment",
        key: vec![("id", id)],
        row: Some(row(
            json!({"id": id, "node_a": a, "node_b": b, "length_m": len, "track_class": "main",
            "gauges": "1067", "electrification": "dc1500"}),
        )),
    }
}

fn count(s: &Store, t: &str) -> i64 {
    s.conn()
        .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn apply_undo_redo() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = store(&dir);
    assert_eq!(s.schema_versions().unwrap(), vec![("shared".to_string(), 4)]);
    let mut h: History<Store> = History::default();
    // 線路を先に、ノードを後に並べても、外部キーの検査は最後なので通る
    let edit = RowEdit::new(
        "線路の確定",
        vec![
            seg(1, 1, 2, 1000.0),
            node(1, "buffer"),
            node(2, "buffer"),
            RowChange {
                table: "h_ip",
                key: vec![("segment_id", 1), ("seq", 0)],
                row: Some(row(
                    json!({"segment_id": 1, "seq": 0, "lon": 139.0, "lat": 35.0, "radius_mode": "auto"}),
                )),
            },
        ],
    );
    let before = s.content_hash().unwrap();
    h.execute(&mut s, Box::new(edit)).unwrap();
    assert_eq!(
        (count(&s, "node"), count(&s, "segment"), count(&s, "h_ip")),
        (2, 1, 1)
    );
    // 既存の線路の長さの変更は UPDATE（子の h_ip が消えない）
    let mut change = seg(1, 1, 2, 1200.0);
    change
        .row
        .as_mut()
        .unwrap()
        .insert("max_speed_kmh".into(), json!(95));
    h.execute(&mut s, Box::new(RowEdit::new("長さの変更", vec![change])))
        .unwrap();
    let len: f64 = s
        .conn()
        .query_row("SELECT length_m FROM segment WHERE id=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!((len, count(&s, "h_ip")), (1200.0, 1));
    assert_eq!(h.undo(&mut s).unwrap(), "長さの変更");
    let len: f64 = s
        .conn()
        .query_row("SELECT length_m FROM segment WHERE id=1", [], |r| r.get(0))
        .unwrap();
    let speed: Option<i64> = s
        .conn()
        .query_row("SELECT max_speed_kmh FROM segment WHERE id=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!((len, speed), (1000.0, None));
    assert_eq!(h.undo(&mut s).unwrap(), "線路の確定");
    assert_eq!(
        (count(&s, "node"), count(&s, "segment"), count(&s, "h_ip")),
        (0, 0, 0)
    );
    assert_eq!(s.content_hash().unwrap(), before);
    h.redo(&mut s).unwrap();
    assert_eq!(
        (count(&s, "node"), count(&s, "segment"), count(&s, "h_ip")),
        (2, 1, 1)
    );
}

#[test]
fn foreign_keys_and_names_are_checked() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = store(&dir);
    // 存在しないノードを指す線路は、トランザクションの終わりで拒否され、何も残らない
    let bad = RowEdit::new("x", vec![seg(1, 1, 9, 10.0), node(1, "buffer")]);
    assert!(bad.apply(&mut s).is_err());
    assert_eq!(count(&s, "segment"), 0);
    assert_eq!(count(&s, "node"), 0);
    // 表名に記号は使えない
    let evil = RowEdit::new(
        "x",
        vec![RowChange {
            table: "node; DROP TABLE node",
            key: vec![("id", 1)],
            row: None,
        }],
    );
    assert!(evil.apply(&mut s).is_err());
    // CHECK 制約（node_a <> node_b）
    let selfloop = RowEdit::new("x", vec![node(1, "buffer"), seg(1, 1, 1, 10.0)]);
    assert!(selfloop.apply(&mut s).is_err());
}

#[test]
fn settings_are_undoable() {
    use rail_store::edit::{get_setting, SetSetting};
    let dir = tempfile::tempdir().unwrap();
    let mut s = store(&dir);
    let mut h: History<Store> = History::default();
    assert_eq!(get_setting(&s, "cost_mode").unwrap(), None);
    let set = |v: Option<serde_json::Value>| SetSetting {
        key: "cost_mode".into(),
        value: v,
        label: "建設費モード".into(),
    };
    h.execute(&mut s, Box::new(set(Some(json!(true))))).unwrap();
    assert_eq!(get_setting(&s, "cost_mode").unwrap(), Some(json!(true)));
    h.execute(&mut s, Box::new(set(Some(json!(false))))).unwrap();
    assert_eq!(get_setting(&s, "cost_mode").unwrap(), Some(json!(false)));
    h.undo(&mut s).unwrap();
    assert_eq!(get_setting(&s, "cost_mode").unwrap(), Some(json!(true)));
    h.undo(&mut s).unwrap();
    assert_eq!(get_setting(&s, "cost_mode").unwrap(), None);
}

//! FT-006 受け入れ：両製品のファイルを互いに誤って開けない。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use freight_world::freight_profile;
use rail_store::{shared_component, NewProject, Profile, Store, StoreError};

/// 創造鉄路（旅客）のファイル形式。旅客側は後回しのため、ここでは共通部品だけの仮の形式で代用する。
fn passenger_profile() -> Profile {
    Profile {
        product: "passenger",
        app_tag: "KRW1",
        extension: "krw",
        app_version: "0.0.0",
        components: vec![shared_component()],
    }
}

fn np() -> NewProject {
    NewProject {
        uuid: "x".into(),
        name: "相互".into(),
        seed: 1,
        now_ms: 0,
    }
}

#[test]
fn products_do_not_open_each_others_files() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.krf");
    let p = dir.path().join("b.krw");
    Store::create(&f, freight_profile(), np())
        .unwrap()
        .close()
        .unwrap();
    Store::create(&p, passenger_profile(), np())
        .unwrap()
        .close()
        .unwrap();

    match Store::open(&p, freight_profile(), 0, None) {
        Err(StoreError::OtherProduct { kind }) => assert_eq!(kind, "創造鉄路のプロジェクト"),
        other => panic!("{other:?}"),
    }
    match Store::open(&f, passenger_profile(), 0, None) {
        Err(e @ StoreError::OtherProduct { .. }) => {
            assert_eq!(
                e.to_domain().message_ja,
                "このファイルは創造貨物鉄路のプロジェクトです。対応するアプリで開いてください。"
            );
        }
        other => panic!("{other:?}"),
    }
    // 自分のファイルは開ける
    let (s, _) = Store::open(&f, freight_profile(), 0, None).unwrap();
    assert_eq!(
        s.schema_versions().unwrap(),
        vec![("freight".to_string(), 1), ("shared".to_string(), 5)]
    );
    assert_eq!(
        s.conn()
            .pragma_query_value(None, "application_id", |r| r.get::<_, i32>(0))
            .unwrap(),
        0x4B52_4631
    );
}

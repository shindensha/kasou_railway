//! # freight-world
//!
//! 創造貨物鉄路の産業・品目・レシピ（F04）。M1 ではファイル形式（CR-09）だけを持つ。
//!
//! trace: FT-006

use rail_store::{shared_component, Component, Migration, Profile};

/// アプリの版（Cargo の版と同じ）。
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 貨物拡張スキーマ部品。
pub fn freight_component() -> Component {
    Component {
        name: "freight",
        migrations: FREIGHT_MIGRATIONS,
    }
}

static FREIGHT_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "init",
    sql: include_str!("../migrations/V1__init.sql"),
}];

/// 創造貨物鉄路のプロジェクトファイル（`.krf`、application_id = `KRF1`）。
pub fn freight_profile() -> Profile {
    Profile {
        product: "freight",
        app_tag: "KRF1",
        extension: "krf",
        app_version: APP_VERSION,
        components: vec![shared_component(), freight_component()],
    }
}

//! # freight-world
//!
//! 創造貨物鉄路の産業・品目・レシピ（F04）とファイル形式（CR-09）。
//!
//! - [`catalog`]：品目カタログと種類（レシピ）、検証（FT-201・FT-202）
//! - [`production`]：生産エンジン（原料拠点・加工工場、FT-203）
//! - [`storage`]：倉庫・消費地の入出庫（FT-204）
//! - [`calendar`]：ゲーム内の暦と季節・曜日の変動（FT-205）
//!
//! trace: FT-006

pub mod calendar;
pub mod catalog;
pub mod production;
pub mod storage;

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

static FREIGHT_MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../migrations/V1__init.sql"),
    },
    Migration {
        version: 2,
        name: "catalog_overrides",
        sql: include_str!("../migrations/V2__catalog_overrides.sql"),
    },
];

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

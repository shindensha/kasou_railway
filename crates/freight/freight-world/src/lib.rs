//! # freight-world
//!
//! 創造貨物鉄路の産業・品目・レシピ（F04）とファイル形式（CR-09）。
//!
//! - [`catalog`]：品目カタログと種類（レシピ）、検証（FT-201・FT-202）
//! - [`production`]：生産エンジン（原料拠点・加工工場、FT-203）
//! - [`storage`]：倉庫・消費地の入出庫（FT-204）
//! - [`calendar`]：ゲーム内の暦と季節・曜日の変動（FT-205）
//! - [`geom`]：工場の形の面積・重心・自己交差（FT-206）
//! - [`port`]：港のふ頭の既定値と船の入出港（FT-212・FT-213）
//! - [`site`]：拠点の規模と日ごとの見通し（FT-206・FT-209・FT-211）
//! - [`wagon`]：貨車形式の貨物の項目と貨車個体の状態（FT-301）
//! - [`container`]：コンテナの形式・個体とコンテナ車への積付け（FT-302）
//! - [`consist_rules`]：連結順序の規則（危険物の隔離・控車・重量配分、FT-303・FT-305）
//!
//! trace: FT-006

pub mod calendar;
pub mod catalog;
pub mod consist_rules;
pub mod container;
pub mod geom;
pub mod port;
pub mod production;
pub mod site;
pub mod storage;
pub mod wagon;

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
    Migration {
        version: 3,
        name: "site",
        sql: include_str!("../migrations/V3__site.sql"),
    },
    Migration {
        version: 4,
        name: "port",
        sql: include_str!("../migrations/V4__port.sql"),
    },
    Migration {
        version: 5,
        name: "wagon",
        sql: include_str!("../migrations/V5__wagon.sql"),
    },
    Migration {
        version: 6,
        name: "container",
        sql: include_str!("../migrations/V6__container.sql"),
    },
    Migration {
        version: 7,
        name: "freight_facility",
        sql: include_str!("../migrations/V7__freight_facility.sql"),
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

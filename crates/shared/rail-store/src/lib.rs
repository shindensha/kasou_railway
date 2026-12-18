//! # rail-store
//!
//! プロジェクトファイル（SQLite）の作成・オープン・スキーマ移行（T-006、FT-006/CR-09）。
//!
//! - ファイルは **共通スキーマ（`shared`）＋製品拡張（例 `freight`）** の部品で構成する。
//! - 製品ごとに `PRAGMA application_id` を変え、他製品・他アプリのファイルを誤って開かない。
//! - 版は `schema_versions(component, version)`。移行は共通→製品の順に1版ずつ、各版をトランザクションで。
//! - ファイルの版が本アプリより新しければ開かない（読取専用でも開かない）。
//!
//! trace: T-006, FT-006

mod dump;
pub mod edit;
mod error;
mod profile;
mod store;

pub use dump::content_hash;
pub use error::StoreError;
pub use profile::{app_id_from_tag, app_id_to_tag, known_file_kind, Component, Migration, Profile};
pub use store::{NewProject, OpenReport, ProjectMeta, Store};

/// 共通スキーマ部品。
pub fn shared_component() -> Component {
    Component {
        name: "shared",
        migrations: SHARED_MIGRATIONS,
    }
}

static SHARED_MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../migrations/shared/V1__init.sql"),
    },
    Migration {
        version: 2,
        name: "track",
        sql: include_str!("../migrations/shared/V2__track.sql"),
    },
    Migration {
        version: 3,
        name: "track_edit",
        sql: include_str!("../migrations/shared/V3__track_edit.sql"),
    },
    Migration {
        version: 4,
        name: "rolling_stock",
        sql: include_str!("../migrations/shared/V4__rolling_stock.sql"),
    },
    Migration {
        version: 5,
        name: "station",
        sql: include_str!("../migrations/shared/V5__station.sql"),
    },
    Migration {
        version: 6,
        name: "signal",
        sql: include_str!("../migrations/shared/V6__signal.sql"),
    },
    Migration {
        version: 7,
        name: "block",
        sql: include_str!("../migrations/shared/V7__block.sql"),
    },
    Migration {
        version: 8,
        name: "clearance",
        sql: include_str!("../migrations/shared/V8__clearance.sql"),
    },
    Migration {
        version: 9,
        name: "timetable",
        sql: include_str!("../migrations/shared/V9__timetable.sql"),
    },
];

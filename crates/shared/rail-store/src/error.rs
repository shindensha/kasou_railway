use rail_core::{DomainError, ErrorCode};

/// 保存層のエラー。利用者向けの文は [`StoreError::to_domain`] で日本語にする。
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("本ゲームのファイルではありません（application_id={found}）")]
    NotOurFile { found: String },
    #[error("別の製品のファイルです：{kind}")]
    OtherProduct { kind: &'static str },
    #[error("ファイルが破損しています：{0}")]
    Corrupt(String),
    #[error("新しい版のアプリで作成されたファイルです（{component}: ファイル v{file} > 対応 v{supported}）")]
    TooNew {
        component: String,
        file: u32,
        supported: u32,
    },
    #[error("ファイルに必要な部品がありません：{0}")]
    MissingComponent(String),
    #[error("移行に失敗しました（{component} v{to}）：{source}")]
    Migration {
        component: String,
        to: u32,
        source: rusqlite::Error,
    },
    #[error("SQLite エラー：{0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("ファイル操作エラー：{0}")]
    Io(#[from] std::io::Error),
    #[error("内部エラー：{0}")]
    Internal(String),
}

impl StoreError {
    pub fn code(&self) -> ErrorCode {
        let n = match self {
            StoreError::NotOurFile { .. } => 1,
            StoreError::OtherProduct { .. } => 2,
            StoreError::Corrupt(_) => 3,
            StoreError::TooNew { .. } => 4,
            StoreError::MissingComponent(_) => 5,
            StoreError::Migration { .. } => 6,
            StoreError::Sqlite(_) => 7,
            StoreError::Io(_) => 8,
            StoreError::Internal(_) => 900,
        };
        ErrorCode::new("DAT", n)
    }

    pub fn to_domain(&self) -> DomainError {
        let msg = match self {
            StoreError::NotOurFile { .. } => "本ゲームのファイルではありません。".to_string(),
            StoreError::OtherProduct { kind } => {
                format!("このファイルは{kind}です。対応するアプリで開いてください。")
            }
            StoreError::Corrupt(_) => {
                "ファイルが破損しています。自動保存・バックアップからの復旧を試してください。".into()
            }
            StoreError::TooNew { .. } => {
                "新しい版のアプリで作成されたファイルです。アプリを更新してから開いてください。".into()
            }
            StoreError::MissingComponent(c) => format!("ファイルに必要なデータ（{c}）がありません。"),
            StoreError::Migration { .. } => {
                "古い版のファイルの変換に失敗しました。元のファイルは変更されていません。".into()
            }
            StoreError::Sqlite(_) | StoreError::Io(_) => "ファイルの読み書きに失敗しました。".into(),
            StoreError::Internal(_) => "内部エラーが発生しました。".into(),
        };
        DomainError::new(self.code(), msg).with_detail(self.to_string())
    }
}

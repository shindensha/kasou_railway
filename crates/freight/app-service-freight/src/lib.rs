//! # app-service-freight
//!
//! UI（Tauri）・CLI から呼ばれるユースケース層（02章 §5.1 のスレッド構成）。
//!
//! - [`writer`]：`svc-writer` スレッド。プロジェクト（SQLite）への書き込みを1本に直列化する
//! - [`calc`]：重い計算を別スレッドで実行し、進捗を通知、中断できる（T-007）
//! - [`api`]：UI に返すエラー `ApiError{code, message_ja, detail, entity_ids}`（NFR-006）
//!
//! trace: T-007, FT-008

pub mod api;
pub mod calc;
pub mod writer;

pub use api::{ApiError, ApiResult};
pub use calc::{CalcPool, JobId, Progress};
pub use writer::{ProjectInfo, Writer};

/// 現在時刻（UNIX ミリ秒）。ドメイン層は時計を持たず、ここで与える。
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

//! 共有コア：ダイヤの土台（DES-06）。
//!
//! - [`path`]：列車の経路探索（経由点・折返し・軌間や電化が合わない線路の除外、T-401）
//! - [`train`]：列車モデル・停車パターン・余裕時分と時刻の計算（T-401・T-402）
//! - [`blocking`]：資源モデルと占有時間（ブロッキングタイム、T-501）
//! - [`conflict`]：占有時間の重なりによる競合検出（T-502）
//! - [`repair`]：局所修復（単線交換・急行の追越し・駅構内の番線変更、T-503・T-504）
//! - [`time`]：時刻の表現（運行日 0 時からのミリ秒）
//!
//! 画面・保存には依存しない（NFR-005）。
//!
//! trace: T-401, T-402, T-501, T-502, T-503, T-504

pub mod blocking;
pub mod conflict;
pub mod path;
pub mod repair;
pub mod time;
pub mod train;

pub use blocking::{
    blocking_times, line_uses, BlockingParams, Motion, Occupation, Resource, ResourceUse, Setup,
};
pub use conflict::{detect_conflicts, detect_conflicts_with, Conflict, ConflictKind, MERGE_GAP_MS};
pub use path::{find_path, PathError, PathOptions, ResolvedPath, Via};
pub use time::{format_hms, parse_hms, round_up, TimeMs};
pub use train::{MarginSpec, StopKind, StopPattern, Train, TrainError, TrainStop};

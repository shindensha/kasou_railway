//! # rail-core
//!
//! 創造鉄路・創造貨物鉄路の共有コアの最下層。製品固有の知識は持たない（F02 §1）。
//!
//! - [`id`]：型付きID・ID採番・安定UUID（UUIDv7）
//! - [`time`]：シミュレーション時刻（i64 ミリ秒、02章 §5.2）
//! - [`units`]：距離・速度
//! - [`geo`]：経緯度・線形参照
//! - [`error`]：エラーコード体系 `E-<領域>-<番号>`（02章 §7）
//! - [`rng`]：サブシステムごとに派生する決定論的乱数（ChaCha8）
//! - [`num`]：決定論的な総和（Kahan）
//! - [`command`]：コマンドパターンと Undo/Redo（T-011）
//!
//! trace: T-005, T-011

pub mod cancel;
pub mod command;
pub mod error;
pub mod geo;
pub mod id;
pub mod num;
pub mod rng;
pub mod time;
pub mod units;

pub use cancel::CancelToken;
pub use error::{DomainError, ErrorCode};
pub use time::{SimDuration, SimTime};
pub use units::{Meters, MetersPerSecond};

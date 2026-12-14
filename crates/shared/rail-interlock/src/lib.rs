//! # rail-interlock
//!
//! 信号・閉塞・連動（04章 §4〜8）。線路網（rail-track）の線路の上に、軌道回路の継目と信号機を置く。
//!
//! - [`model`]：線路上の位置、継目、信号機（種別・向き・現示体系・手動/自動の別）
//! - [`tvd`]：継目で線路を区切った軌道回路（TVD）。どの位置もちょうど1つの軌道回路に属する（T-207）
//! - [`aspect`]：現示体系（3〜6 現示）、分岐側の進路の現示の抑え、信号間隔の式（T-208）
//! - [`generate`]：継目・出発・場内・閉塞信号の自動配置（T-207・T-208）
//! - [`check`]：手動編集の後の検査（軌道回路の区切り・信号間隔・警標）
//!
//! trace: T-207, T-208

pub mod aspect;
pub mod chain;
pub mod check;
pub mod generate;
pub mod model;
pub mod tvd;

pub use aspect::{Aspect, AspectSystem, BrakeSpec};
pub use check::{check, CheckInput, Issue};
pub use generate::{generate, GenInput, Generated, NewSignal};
pub use model::{Joint, Loc, Origin, Signal, SignalKind};
pub use tvd::{Piece, Tvd, TvdMap};

//! # rail-interlock
//!
//! 信号・閉塞・連動（04章 §4〜8）。線路網（rail-track）の線路の上に、軌道回路の継目と信号機を置く。
//!
//! - [`model`]：線路上の位置、継目、信号機（種別・向き・現示体系・手動/自動の別）
//! - [`tvd`]：継目で線路を区切った軌道回路（TVD）。どの位置もちょうど1つの軌道回路に属する（T-207）
//! - [`aspect`]：現示体系（3〜6 現示）、分岐側の進路の現示の抑え、信号間隔の式（T-208）
//! - [`generate`]：継目・出発・場内・閉塞信号の自動配置（T-207・T-208）
//! - [`check`]：手動編集の後の検査（軌道回路の区切り・信号間隔・警標）
//! - [`route`]：進路の自動生成（過走余裕・側面防護・制限速度）と競合表（T-209）
//! - [`interlock`]：連動（進路の設定・鎖錠・接近鎖錠・区分解錠・取消・分岐器・故障、安全不変条件）（T-210）
//! - [`block`]：駅間区間と閉塞方式（自動閉塞・単線自動閉塞・駅間1閉塞・票券・移動閉塞）（T-211）
//! - [`fuzz`]：連動の性質テスト（ランダムな操作と列車の移動で安全不変条件を確かめる）（T-210）
//!
//! trace: T-207, T-208, T-209, T-210, T-211

pub mod aspect;
pub mod block;
pub mod chain;
pub mod check;
pub mod fuzz;
pub mod generate;
pub mod interlock;
pub mod model;
pub mod route;
#[cfg(test)]
pub(crate) mod testutil;
pub mod tvd;

pub use aspect::{Aspect, AspectSystem, BrakeSpec};
pub use block::{find_sections, route_sections, BlockMethod, BlockSetup, HeadwayModel, Section};
pub use check::{check, CheckInput, Issue};
pub use generate::{generate, GenInput, Generated, NewSignal};
pub use interlock::{Interlocking, Refusal, RouteState};
pub use model::{Joint, Loc, Origin, Signal, SignalKind};
pub use route::{
    conflict, conflict_table, routes, ConflictKind, Route, RouteInput, RouteKind, SignalRef, Span, SwitchPos,
};
pub use tvd::{Piece, Tvd, TvdMap};

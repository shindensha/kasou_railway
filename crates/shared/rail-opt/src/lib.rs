//! # rail-opt
//!
//! 最適化の共通部。M1 では MILP ソルバの抽象（[`MilpSolver`]）と HiGHS 実装、性能確認用の例題を持つ
//! （T-012 技術スパイク、02章 §1.1）。局所修復・LNS などの本体は M5（T-503〜T-506）で作る。
//!
//! trace: T-012

pub mod bench;
pub mod global;
pub mod highs_solver;
pub mod model;

pub use highs_solver::HighsSolver;
pub use model::{MilpModel, Sense, SolveLimits, SolveOutcome, SolveStatus, SolverError, VarKind};

use rail_core::CancelToken;

/// MILP ソルバの抽象（02章 §4.1）。HiGHS（既定）と OR-Tools サイドカー（任意）を差し替えられる。
pub trait MilpSolver: Send + Sync {
    fn name(&self) -> &'static str;
    fn solve(
        &self,
        model: &MilpModel,
        limits: SolveLimits,
        cancel: &CancelToken,
    ) -> Result<SolveOutcome, SolverError>;
}

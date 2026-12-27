//! # rail-opt
//!
//! 最適化の共通部：MILP ソルバの抽象（[`MilpSolver`]、02章 §1.1）と、ダイヤの全体最適化（[`global`]）。
//! 既定のソルバは OR-Tools CP-SAT（[`cpsat`]、別プロセス）、予備は HiGHS（OI-07 の決定）。
//!
//! trace: T-012, T-506

pub mod bench;
pub mod cpsat;
pub mod diagnose;
pub mod global;
pub mod highs_solver;
pub mod model;

pub use cpsat::{CpSatSolver, FallbackSolver};
pub use highs_solver::HighsSolver;
pub use model::{MilpModel, Sense, SolveLimits, SolveOutcome, SolveStatus, SolverError, VarKind};

use rail_core::CancelToken;

/// MILP ソルバの抽象（02章 §4.1）。OR-Tools CP-SAT（既定）と HiGHS（予備）を差し替えられる。
pub trait MilpSolver: Send + Sync {
    fn name(&self) -> &'static str;
    fn solve(
        &self,
        model: &MilpModel,
        limits: SolveLimits,
        cancel: &CancelToken,
    ) -> Result<SolveOutcome, SolverError>;
}

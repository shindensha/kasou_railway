//! HiGHS（MIT、静的リンク）による実装。

use crate::model::{MilpModel, Sense, SolveLimits, SolveOutcome, SolveStatus, SolverError, VarKind};
use crate::MilpSolver;
use highs::{HighsModelStatus, RowProblem};
use rail_core::CancelToken;

#[derive(Debug, Default, Clone, Copy)]
pub struct HighsSolver;

fn bound(lb: f64, ub: f64) -> (f64, f64) {
    (
        if lb.is_finite() { lb } else { f64::NEG_INFINITY },
        if ub.is_finite() { ub } else { f64::INFINITY },
    )
}

impl MilpSolver for HighsSolver {
    fn name(&self) -> &'static str {
        "highs"
    }

    fn solve(
        &self,
        m: &MilpModel,
        limits: SolveLimits,
        cancel: &CancelToken,
    ) -> Result<SolveOutcome, SolverError> {
        if cancel.is_cancelled() {
            return Err(SolverError::Cancelled);
        }
        let t0 = std::time::Instant::now();
        let mut pb = RowProblem::default();
        let cols: Vec<highs::Col> = m
            .vars
            .iter()
            .map(|v| {
                let (lb, ub) = bound(v.lb, v.ub);
                match v.kind {
                    VarKind::Continuous => pb.add_column(v.obj, lb..=ub),
                    VarKind::Integer | VarKind::Binary => pb.add_integer_column(v.obj, lb..=ub),
                }
            })
            .collect();
        for r in &m.rows {
            let (lb, ub) = bound(r.lb, r.ub);
            let terms: Vec<(highs::Col, f64)> = r.terms.iter().map(|&(i, c)| (cols[i], c)).collect();
            pb.add_row(lb..=ub, terms);
        }
        let sense = match m.sense {
            Sense::Minimize => highs::Sense::Minimise,
            Sense::Maximize => highs::Sense::Maximise,
        };
        let mut model = pb.optimise(sense);
        model.make_quiet();
        model.set_option("threads", limits.threads.max(1) as i32);
        model.set_option("random_seed", (limits.seed % i32::MAX as u64) as i32);
        model.set_option("mip_rel_gap", limits.mip_rel_gap);
        if let Some(t) = limits.time_limit_s {
            model.set_option("time_limit", t);
        }
        if let Some(n) = limits.node_limit {
            model.set_option("mip_max_nodes", n.min(i32::MAX as u64) as i32);
        }
        // 注：HiGHS の割り込みコールバックは highs クレート 2.x では公開されていない。
        // 中断は時間制限で代用し、M5（T-506）で LNS の各反復の間に CancelToken を確認する設計とする。
        let solved = model.solve();
        let elapsed_ms = t0.elapsed().as_millis() as u64;
        let status = solved.status();
        let sol = solved.get_solution();
        let values = sol.columns().to_vec();
        let objective = |vals: &[f64]| m.vars.iter().zip(vals).map(|(v, x)| v.obj * x).sum::<f64>();
        let out = match status {
            HighsModelStatus::Optimal => SolveOutcome {
                status: SolveStatus::Optimal,
                objective: Some(objective(&values)),
                values,
                elapsed_ms,
            },
            HighsModelStatus::Infeasible => SolveOutcome {
                status: SolveStatus::Infeasible,
                objective: None,
                values: vec![],
                elapsed_ms,
            },
            HighsModelStatus::ReachedTimeLimit | HighsModelStatus::ReachedIterationLimit => {
                if solved.primal_solution_status() == highs::HighsSolutionStatus::Feasible
                    && values.len() == m.vars.len()
                {
                    SolveOutcome {
                        status: SolveStatus::Feasible,
                        objective: Some(objective(&values)),
                        values,
                        elapsed_ms,
                    }
                } else {
                    SolveOutcome {
                        status: SolveStatus::NoSolution,
                        objective: None,
                        values: vec![],
                        elapsed_ms,
                    }
                }
            }
            other => return Err(SolverError::Backend(format!("{other:?}"))),
        };
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    #[test]
    fn small_mip() {
        // max 3x + 2y  s.t. x + y <= 4, x + 3y <= 6, x <= 3, 整数
        let mut m = MilpModel::new(Sense::Maximize);
        let x = m.add_var("x", VarKind::Integer, 0.0, 3.0, 3.0);
        let y = m.add_var("y", VarKind::Integer, 0.0, f64::INFINITY, 2.0);
        m.add_row("c1", f64::NEG_INFINITY, 4.0, vec![(x, 1.0), (y, 1.0)]);
        m.add_row("c2", f64::NEG_INFINITY, 6.0, vec![(x, 1.0), (y, 3.0)]);
        let r = HighsSolver.solve(&m, SolveLimits::default(), &CancelToken::new());
        let Ok(r) = r else { panic!("{r:?}") };
        assert_eq!(r.status, SolveStatus::Optimal);
        assert!((r.objective.unwrap_or(0.0) - 11.0).abs() < 1e-6);
    }

    #[test]
    fn infeasible_and_cancel() {
        let mut m = MilpModel::new(Sense::Minimize);
        let x = m.add_var("x", VarKind::Binary, 0.0, 1.0, 1.0);
        m.add_row("c", 2.0, f64::INFINITY, vec![(x, 1.0)]);
        let r = HighsSolver.solve(&m, SolveLimits::default(), &CancelToken::new());
        assert!(matches!(
            r,
            Ok(SolveOutcome {
                status: SolveStatus::Infeasible,
                ..
            })
        ));
        let c = CancelToken::new();
        c.cancel();
        assert!(matches!(
            HighsSolver.solve(&m, SolveLimits::default(), &c),
            Err(SolverError::Cancelled)
        ));
    }
}

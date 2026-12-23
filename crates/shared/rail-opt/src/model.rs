use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Sense {
    Minimize,
    Maximize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum VarKind {
    Continuous,
    Integer,
    Binary,
}

#[derive(Debug, Clone, Serialize)]
pub struct Var {
    pub name: String,
    pub kind: VarKind,
    pub lb: f64,
    pub ub: f64,
    pub obj: f64,
}

/// `lb <= Σ coef·x <= ub`
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub name: String,
    pub lb: f64,
    pub ub: f64,
    pub terms: Vec<(usize, f64)>,
}

/// ソルバに依存しない MILP の表現。
#[derive(Debug, Clone, Serialize)]
pub struct MilpModel {
    pub sense: Sense,
    pub vars: Vec<Var>,
    pub rows: Vec<Row>,
    /// 連続変数の刻み：この倍数だけに限っても最適値が変わらないことを、モデルを作る側が保証する。
    /// 整数だけを扱うソルバ（CP-SAT）が使い、粗いほど速い。既定は 0.001（秒の変数ならミリ秒）
    pub grid: f64,
}

impl MilpModel {
    pub fn new(sense: Sense) -> Self {
        Self {
            sense,
            vars: Vec::new(),
            rows: Vec::new(),
            grid: 0.001,
        }
    }
    pub fn add_var(&mut self, name: impl Into<String>, kind: VarKind, lb: f64, ub: f64, obj: f64) -> usize {
        let (lb, ub) = if kind == VarKind::Binary {
            (0.0, 1.0)
        } else {
            (lb, ub)
        };
        self.vars.push(Var {
            name: name.into(),
            kind,
            lb,
            ub,
            obj,
        });
        self.vars.len() - 1
    }
    pub fn add_row(&mut self, name: impl Into<String>, lb: f64, ub: f64, terms: Vec<(usize, f64)>) {
        self.rows.push(Row {
            name: name.into(),
            lb,
            ub,
            terms,
        });
    }
    pub fn n_integer(&self) -> usize {
        self.vars.iter().filter(|v| v.kind != VarKind::Continuous).count()
    }
}

/// 計算の制限。再現性が必要な場面（CI・リプレイ）では時間ではなく反復・ノード数とシードで縛る（02章 §5.2 規則6）。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct SolveLimits {
    pub time_limit_s: Option<f64>,
    pub node_limit: Option<u64>,
    pub mip_rel_gap: f64,
    pub seed: u64,
    pub threads: usize,
}

impl Default for SolveLimits {
    fn default() -> Self {
        Self {
            time_limit_s: Some(30.0),
            node_limit: None,
            mip_rel_gap: 1e-4,
            seed: 0,
            threads: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SolveStatus {
    Optimal,
    /// 制限に達したが実行可能解あり
    Feasible,
    Infeasible,
    /// 制限に達し、解なし
    NoSolution,
}

#[derive(Debug, Clone, Serialize)]
pub struct SolveOutcome {
    pub status: SolveStatus,
    pub objective: Option<f64>,
    pub values: Vec<f64>,
    pub elapsed_ms: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum SolverError {
    #[error("ソルバのエラー：{0}")]
    Backend(String),
    #[error("中断されました")]
    Cancelled,
}

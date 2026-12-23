//! MILP のモデルを、CP-SAT の整数だけのモデルに直す。
//!
//! - 連続変数 x は、モデルの刻み g（[`MilpModel::grid`]）で割った x' = x / g の整数にする
//! - 行は全体に 10 の累乗を掛けて係数を整数にし、上下限は内側に丸める（x' は整数なので正確）
//! - 整数に直せない行（係数が無理数など）はエラー。目的関数だけは丸めて近似する

use crate::model::{MilpModel, Sense, VarKind};

/// 上下限のない変数の範囲（刻みの単位。CP-SAT は有限の範囲だけを受け付ける）
const WIDE: i64 = 1 << 40;
/// 行に掛ける倍率の上限（10 の累乗）
const MAX_POW: i32 = 9;
/// 係数の大きさの上限（f64 の誤差が 1 より十分小さく、CP-SAT の計算もあふれない）
const EXACT: f64 = 1.0e13;

#[derive(Debug, Clone, PartialEq)]
pub struct CpLinear {
    pub vars: Vec<i32>,
    pub coeffs: Vec<i64>,
    pub lb: i64,
    pub ub: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CpModel {
    /// 変数の範囲
    pub vars: Vec<(i64, i64)>,
    pub rows: Vec<CpLinear>,
    /// 最小にする式。`scale` を掛けると元の目的関数の値（最大化なら負）
    pub objective: Vec<(i32, i64)>,
    pub scale: f64,
    /// もともと範囲が空の変数・行がある（解なし。CP-SAT は受け付けない）
    pub empty: bool,
    unit: Vec<f64>,
}

impl CpModel {
    /// 解を元の変数の値に戻す。
    pub fn values(&self, x: &[i64]) -> Vec<f64> {
        x.iter().zip(&self.unit).map(|(v, u)| *v as f64 / u).collect()
    }
}

fn tol(v: f64) -> f64 {
    1e-6 + v.abs() * 1e-14
}

/// 全部を `10^k` 倍すると整数になる最小の k で、倍率と整数を返す。
fn to_integers(c: &[f64]) -> Option<(f64, Vec<i64>)> {
    (0..=MAX_POW).find_map(|k| {
        let f = 10f64.powi(k);
        let v: Option<Vec<i64>> = c
            .iter()
            .map(|x| {
                let y = x * f;
                let r = y.round();
                ((y - r).abs() <= tol(y) && r.abs() < EXACT && (r != 0.0 || *x == 0.0)).then_some(r as i64)
            })
            .collect();
        Some((f, v?))
    })
}

fn lower(v: f64) -> Option<i64> {
    if v.is_nan() {
        None
    } else if v == f64::NEG_INFINITY {
        Some(i64::MIN)
    } else if v == f64::INFINITY {
        Some(i64::MAX)
    } else {
        let r = (v - tol(v)).ceil();
        (r.abs() < EXACT).then_some(r as i64)
    }
}

fn upper(v: f64) -> Option<i64> {
    if v.is_nan() {
        None
    } else if v == f64::INFINITY {
        Some(i64::MAX)
    } else if v == f64::NEG_INFINITY {
        Some(i64::MIN)
    } else {
        let r = (v + tol(v)).floor();
        (r.abs() < EXACT).then_some(r as i64)
    }
}

pub fn to_cp(m: &MilpModel) -> Result<CpModel, String> {
    if !(m.grid.is_finite() && m.grid > 0.0) {
        return Err("連続変数の刻みが正しくありません".into());
    }
    if m.vars.len() > i32::MAX as usize {
        return Err("変数が多すぎます".into());
    }
    let unit: Vec<f64> = m
        .vars
        .iter()
        .map(|v| {
            if v.kind == VarKind::Continuous {
                1.0 / m.grid
            } else {
                1.0
            }
        })
        .collect();
    let mut empty = false;
    let mut vars = Vec::with_capacity(m.vars.len());
    for (v, u) in m.vars.iter().zip(&unit) {
        if v.lb.is_nan() || v.ub.is_nan() || !v.obj.is_finite() {
            return Err(format!("変数 {} に不正な数値があります", v.name));
        }
        if v.lb > v.ub || v.lb == f64::INFINITY || v.ub == f64::NEG_INFINITY {
            empty = true;
            vars.push((0, 0));
            continue;
        }
        let lb = lower(v.lb * u)
            .ok_or_else(|| format!("変数 {} の下限を整数に直せません", v.name))?
            .max(-WIDE);
        let ub = upper(v.ub * u)
            .ok_or_else(|| format!("変数 {} の上限を整数に直せません", v.name))?
            .min(WIDE);
        // もともと範囲が空でないのに、刻みの上に値がない
        if lb > ub {
            return Err(format!("変数 {} の範囲を整数に直せません", v.name));
        }
        vars.push((lb, ub));
    }
    let mut rows = Vec::with_capacity(m.rows.len());
    for r in &m.rows {
        if r.lb.is_nan() || r.ub.is_nan() {
            return Err(format!("行 {} に不正な数値があります", r.name));
        }
        if r.lb > r.ub || r.lb == f64::INFINITY || r.ub == f64::NEG_INFINITY {
            empty = true;
            continue;
        }
        // 同じ変数が2回出てもよい（CP-SAT が足し合わせる）
        let c: Vec<f64> = r
            .terms
            .iter()
            .map(|(i, c)| {
                let u = unit
                    .get(*i)
                    .ok_or_else(|| format!("行 {} の変数番号が範囲外です", r.name))?;
                if !c.is_finite() {
                    return Err(format!("行 {} の係数が不正です", r.name));
                }
                Ok(c / u)
            })
            .collect::<Result<_, _>>()?;
        let Some((f, coeffs)) = to_integers(&c) else {
            return Err(format!("行 {} の係数を整数に直せません", r.name));
        };
        let lb = lower(r.lb * f).ok_or_else(|| format!("行 {} の下限を整数に直せません", r.name))?;
        let ub = upper(r.ub * f).ok_or_else(|| format!("行 {} の上限を整数に直せません", r.name))?;
        if lb > ub {
            return Err(format!("行 {} の範囲を整数に直せません", r.name));
        }
        rows.push(CpLinear {
            vars: r.terms.iter().map(|(i, _)| *i as i32).collect(),
            coeffs,
            lb,
            ub,
        });
    }
    let sign = if m.sense == Sense::Minimize { 1.0 } else { -1.0 };
    let cost: Vec<f64> = m.vars.iter().zip(&unit).map(|(v, u)| sign * v.obj / u).collect();
    let (f, obj) = to_integers(&cost).unwrap_or_else(|| {
        let peak = cost.iter().fold(0.0_f64, |a, b| a.max(b.abs()));
        let f = if peak > 0.0 {
            1e6_f64.min((EXACT * 0.5) / peak)
        } else {
            1.0
        };
        (f, cost.iter().map(|c| (c * f).round() as i64).collect())
    });
    Ok(CpModel {
        vars,
        rows,
        objective: obj
            .iter()
            .enumerate()
            .filter(|(_, c)| **c != 0)
            .map(|(i, c)| (i as i32, *c))
            .collect(),
        scale: sign / f,
        empty,
        unit,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const INF: f64 = f64::INFINITY;

    #[test]
    fn seconds_become_milliseconds() {
        let mut m = MilpModel::new(Sense::Minimize);
        let a = m.add_var("a", VarKind::Continuous, 0.5, 90.0, 1.0);
        let b = m.add_var("b", VarKind::Continuous, 0.0, INF, 0.1);
        let y = m.add_var("y", VarKind::Binary, 0.0, 1.0, 30.0);
        // b − a + 120.25·y ≥ 30（係数は秒 → ミリ秒）
        m.add_row("gap", 30.0, INF, vec![(b, 1.0), (a, -1.0), (y, 120.25)]);
        // 0.1·b ≤ 7.12345 は 10 倍して ≤ 71.2345 秒 → 71234 ミリ秒（内側に丸める）
        m.add_row("cut", -INF, 7.12345, vec![(b, 0.1)]);
        let c = to_cp(&m).unwrap();
        assert_eq!(c.vars, vec![(500, 90_000), (0, WIDE), (0, 1)]);
        assert_eq!(c.rows[0].coeffs, vec![1, -1, 120_250]);
        assert_eq!((c.rows[0].lb, c.rows[0].ub), (30_000, i64::MAX));
        assert_eq!(c.rows[1].coeffs, vec![1]);
        assert_eq!((c.rows[1].lb, c.rows[1].ub), (i64::MIN, 71_234));
        // 目的関数は 10 倍：a 10、b 1、y 300,000
        assert_eq!(c.objective, vec![(0, 10), (1, 1), (2, 300_000)]);
        let x = [90_000, 1_234, 1];
        assert_eq!(c.values(&x), vec![90.0, 1.234, 1.0]);
        let j: i64 = c.objective.iter().map(|(i, k)| k * x[*i as usize]).sum();
        assert!((j as f64 * c.scale - (90.0 + 0.1234 + 30.0)).abs() < 1e-9);
        // 刻みを 5 秒にすると、係数も範囲も小さくなる
        m.grid = 5.0;
        m.vars[0].lb = 5.0;
        m.rows.truncate(1);
        m.rows[0].terms[2].1 = 120.0;
        let c = to_cp(&m).unwrap();
        assert_eq!(c.vars[0], (1, 18));
        assert_eq!(c.rows[0].coeffs, vec![5, -5, 120]);
        assert_eq!(c.values(&[18, 2, 1]), vec![90.0, 10.0, 1.0]);
    }

    #[test]
    fn maximize_is_negated_and_unrepresentable_rows_are_errors() {
        let mut m = MilpModel::new(Sense::Maximize);
        let x = m.add_var("x", VarKind::Integer, 0.0, 3.0, 2.0);
        assert!(to_cp(&m).unwrap().scale < 0.0);
        // 1/3 は 10 の累乗では整数にならない
        m.add_row("third", 0.0, 1.0, vec![(x, 1.0 / 3.0)]);
        assert!(to_cp(&m).unwrap_err().contains("third"));
        // 0.0004 秒ちょうど、は 1 ミリ秒の刻みにない
        let mut m = MilpModel::new(Sense::Minimize);
        let a = m.add_var("a", VarKind::Continuous, 0.0, 1.0, 1.0);
        m.add_row("eq", 0.0004, 0.0004, vec![(a, 1.0)]);
        assert!(to_cp(&m).unwrap_err().contains("eq"));
        // もともと空の範囲・+inf/+inf は「解なし」、NaN や範囲外添字はエラー
        let mut m = MilpModel::new(Sense::Minimize);
        m.add_var("a", VarKind::Continuous, 2.0, 1.0, 1.0);
        assert!(to_cp(&m).unwrap().empty);
        let mut m = MilpModel::new(Sense::Minimize);
        m.add_var("a", VarKind::Continuous, INF, INF, 1.0);
        assert!(to_cp(&m).unwrap().empty);
        let mut m = MilpModel::new(Sense::Minimize);
        m.add_var("a", VarKind::Continuous, f64::NAN, 1.0, 1.0);
        assert!(to_cp(&m).is_err());
        let mut m = MilpModel::new(Sense::Minimize);
        m.add_var("a", VarKind::Continuous, 0.0, 1.0, 1.0);
        m.add_row("bad_idx", 0.0, 1.0, vec![(9, 1.0)]);
        assert!(to_cp(&m).is_err());
    }
}

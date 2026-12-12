//! 性能曲線（05章 §1.3、VEH-005・VEH-006、T-302）。
//!
//! 点列 `(速度 km/h, 値)` を区分線形で補間する。最初の点より遅い速度では最初の値、
//! 最後の点より速い速度では最後の値を使う。
//!
//! trace: T-302

use serde::{Deserialize, Serialize};

/// 曲線の点。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub v_kmh: f64,
    /// 加速度・減速度は km/h/s、引張力は kN
    pub y: f64,
}

/// 曲線の種類（検証の上限と表示に使う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CurveKind {
    /// 加速度 [km/h/s]（平坦線・定員乗車時、05章 §1.3）
    Accel,
    /// 減速度 [km/h/s]（常用最大）
    Decel,
    /// 引張力 [kN]（機関車、CR-04）
    Force,
}

impl CurveKind {
    fn max_y(self) -> f64 {
        match self {
            CurveKind::Accel | CurveKind::Decel => 20.0,
            CurveKind::Force => 2000.0,
        }
    }
}

/// 性能曲線。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerfCurve {
    pub points: Vec<CurvePoint>,
}

/// 性能曲線の誤り。
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
pub enum CurveError {
    #[error("点がありません")]
    Empty,
    #[error("{index} 番目の点の値が数ではありません")]
    NotFinite { index: usize },
    #[error("{index} 番目の点の速度が前の点より大きくありません（速度は増える順に並べます）")]
    NotIncreasing { index: usize },
    #[error("{index} 番目の点の速度が 0 未満です")]
    NegativeSpeed { index: usize },
    #[error("{index} 番目の点の値が範囲外です（0〜{max}）")]
    OutOfRange { index: usize, max: f64 },
    #[error("速度 0 の値が 0 です（起動できません）")]
    ZeroAtStart,
}

impl PerfCurve {
    /// 点列から作る（検証はしない）。
    pub fn new(points: &[(f64, f64)]) -> Self {
        Self {
            points: points.iter().map(|&(v_kmh, y)| CurvePoint { v_kmh, y }).collect(),
        }
    }

    /// 速度によらず一定の曲線。
    pub fn constant(y: f64) -> Self {
        Self::new(&[(0.0, y)])
    }

    /// 検証（VEH-006）：速度は単調増加、値は 0 以上・上限以下、速度 0 の値は正。
    pub fn validate(&self, kind: CurveKind) -> Result<(), CurveError> {
        if self.points.is_empty() {
            return Err(CurveError::Empty);
        }
        for (i, p) in self.points.iter().enumerate() {
            let index = i + 1;
            if !p.v_kmh.is_finite() || !p.y.is_finite() {
                return Err(CurveError::NotFinite { index });
            }
            if p.v_kmh < 0.0 {
                return Err(CurveError::NegativeSpeed { index });
            }
            if i > 0 && p.v_kmh <= self.points[i - 1].v_kmh {
                return Err(CurveError::NotIncreasing { index });
            }
            if p.y < 0.0 || p.y > kind.max_y() {
                return Err(CurveError::OutOfRange {
                    index,
                    max: kind.max_y(),
                });
            }
        }
        if self.at(0.0) <= 0.0 {
            return Err(CurveError::ZeroAtStart);
        }
        Ok(())
    }

    /// 速度 `v_kmh` での値（区分線形補間、両端の外は端の値）。
    pub fn at(&self, v_kmh: f64) -> f64 {
        let p = &self.points;
        let Some(first) = p.first() else { return 0.0 };
        if v_kmh <= first.v_kmh {
            return first.y;
        }
        for w in p.windows(2) {
            let (a, b) = (w[0], w[1]);
            if v_kmh <= b.v_kmh {
                let t = (v_kmh - a.v_kmh) / (b.v_kmh - a.v_kmh);
                return a.y + (b.y - a.y) * t;
            }
        }
        p[p.len() - 1].y
    }

    /// 最大値。
    pub fn max(&self) -> f64 {
        self.points.iter().map(|p| p.y).fold(0.0, f64::max)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_piecewise_linear_and_clamps() {
        // 05章 §1.3 の既定の通勤形曲線
        let c = PerfCurve::new(&[
            (0.0, 3.0),
            (35.0, 3.0),
            (50.0, 2.2),
            (70.0, 1.5),
            (90.0, 1.0),
            (110.0, 0.6),
        ]);
        assert!(c.validate(CurveKind::Accel).is_ok());
        assert_eq!(c.at(0.0), 3.0);
        assert_eq!(c.at(35.0), 3.0);
        assert!((c.at(42.5) - 2.6).abs() < 1e-12);
        assert!((c.at(60.0) - 1.85).abs() < 1e-12);
        assert!((c.at(100.0) - 0.8).abs() < 1e-12);
        assert_eq!(c.at(130.0), 0.6);
        assert_eq!(PerfCurve::constant(4.0).at(77.0), 4.0);
    }

    #[test]
    fn validation_errors() {
        let bad = |pts: &[(f64, f64)]| PerfCurve::new(pts).validate(CurveKind::Accel).unwrap_err();
        assert_eq!(
            PerfCurve::new(&[]).validate(CurveKind::Accel),
            Err(CurveError::Empty)
        );
        assert_eq!(
            bad(&[(0.0, 3.0), (0.0, 2.0)]),
            CurveError::NotIncreasing { index: 2 }
        );
        assert_eq!(
            bad(&[(0.0, 3.0), (10.0, -1.0)]),
            CurveError::OutOfRange { index: 2, max: 20.0 }
        );
        assert_eq!(bad(&[(0.0, 0.0), (10.0, 1.0)]), CurveError::ZeroAtStart);
        assert_eq!(bad(&[(-5.0, 3.0)]), CurveError::NegativeSpeed { index: 1 });
        assert_eq!(bad(&[(0.0, f64::NAN)]), CurveError::NotFinite { index: 1 });
        assert!(PerfCurve::new(&[(0.0, 330.0)]).validate(CurveKind::Force).is_ok());
    }
}

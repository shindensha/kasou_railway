//! 走行する経路（05章 §3・§7 の `path`）。
//!
//! 経路の始点からの距離 `s` [m] に沿って、計算に必要な情報だけを持つ（線路網の形には依存しない）。
//! 線路網からの組み立ては製品側（app-service-freight の `runpath`）が行う。
//!
//! trace: T-304

use rail_track::{DeadSection, Electrification, GaugeSet};
use serde::{Deserialize, Serialize};

/// 制限速度の区間 `[from, to]`。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpeedLimit {
    pub from_m: f64,
    pub to_m: f64,
    pub v_kmh: f64,
}

/// 電化・軌間の区間 `[from, to)`。経路全体を隙間なく覆う。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PowerSpan {
    pub from_m: f64,
    pub to_m: f64,
    pub electrification: Electrification,
    pub gauges: GaugeSet,
    pub dead: Option<DeadSection>,
}

/// 経路。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunPath {
    pub length_m: f64,
    /// 施工基面高 `(s, z)` [m]。s の昇順、区分線形
    pub elevation: Vec<(f64, f64)>,
    /// 曲率の大きさ `(s, |1/R|)` [1/m]。s の昇順、区分線形（緩和曲線は直線的に変わる）
    pub curvature: Vec<(f64, f64)>,
    /// 制限速度（重なる所は最も低い値）
    pub limits: Vec<SpeedLimit>,
    /// トンネルの区間 `(from, to)`
    pub tunnels: Vec<(f64, f64)>,
    /// 電化・軌間（始点から終点まで隙間なく）
    pub power: Vec<PowerSpan>,
}

fn sorted_points(name: &str, p: &[(f64, f64)]) -> Result<(), String> {
    for (i, &(s, y)) in p.iter().enumerate() {
        if !s.is_finite() || !y.is_finite() {
            return Err(format!("{name}の {} 番目の点が数ではありません", i + 1));
        }
        if i > 0 && s < p[i - 1].0 {
            return Err(format!("{name}の点が距離の順に並んでいません"));
        }
    }
    Ok(())
}

impl RunPath {
    /// 平坦・直線・単一の電化の経路（試験・概算用）。
    pub fn flat(length_m: f64, electrification: Electrification, gauges: GaugeSet) -> Self {
        Self {
            length_m,
            elevation: vec![(0.0, 0.0), (length_m, 0.0)],
            curvature: vec![],
            limits: vec![],
            tunnels: vec![],
            power: vec![PowerSpan {
                from_m: 0.0,
                to_m: length_m,
                electrification,
                gauges,
                dead: None,
            }],
        }
    }

    /// 検証：長さ・点の並び・制限速度・電化区間が隙間なく覆うこと。
    pub fn validate(&self) -> Result<(), String> {
        if !self.length_m.is_finite() || self.length_m <= 0.0 || self.length_m > 2_000_000.0 {
            return Err("経路の長さが正しくありません（0〜2000km）".into());
        }
        if self.elevation.is_empty() {
            return Err("縦断（施工基面高）がありません".into());
        }
        sorted_points("縦断", &self.elevation)?;
        sorted_points("曲率", &self.curvature)?;
        if self.curvature.iter().any(|p| p.1 < 0.0) {
            return Err("曲率は大きさ（0 以上）で指定します".into());
        }
        for l in &self.limits {
            if !(l.from_m.is_finite() && l.to_m.is_finite() && l.from_m <= l.to_m)
                || !(l.v_kmh.is_finite() && l.v_kmh >= 1.0)
            {
                return Err("制限速度の区間が正しくありません（速度は 1 km/h 以上）".into());
            }
        }
        for &(a, b) in &self.tunnels {
            if !(a.is_finite() && b.is_finite() && a <= b) {
                return Err("トンネルの区間が正しくありません".into());
            }
        }
        let mut at = 0.0;
        for p in &self.power {
            if (p.from_m - at).abs() > 1e-6
                || p.to_m.partial_cmp(&p.from_m) != Some(std::cmp::Ordering::Greater)
            {
                return Err(format!(
                    "電化の区間が {at:.1} m の所で途切れているか、重なっています"
                ));
            }
            at = p.to_m;
        }
        if (at - self.length_m).abs() > 1e-6 {
            return Err(format!("電化の区間が終点まで届いていません（{at:.1} m まで）"));
        }
        Ok(())
    }

    /// `s` での電化区間（区間の境界は後ろの区間、終点は最後の区間）。
    pub fn power_at(&self, s: f64) -> &PowerSpan {
        let i = self.power.partition_point(|p| p.to_m <= s);
        &self.power[i.min(self.power.len() - 1)]
    }
}

/// 区分線形の点列を `x` で補間する（両端の外は端の値）。
pub(crate) fn interp(p: &[(f64, f64)], x: f64) -> f64 {
    let Some(&(s0, y0)) = p.first() else { return 0.0 };
    if x <= s0 {
        return y0;
    }
    let i = p.partition_point(|q| q.0 <= x);
    if i >= p.len() {
        return p[p.len() - 1].1;
    }
    let (a, b) = (p[i - 1], p[i]);
    if b.0 == a.0 {
        return b.1;
    }
    a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)
}

/// 区分線形の関数の積分 ∫₀ˣ を速く求めるための累積表。
pub(crate) struct Integral {
    pts: Vec<(f64, f64)>,
    cum: Vec<f64>,
}

impl Integral {
    pub(crate) fn new(pts: &[(f64, f64)]) -> Self {
        let mut cum = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if i == 0 {
                // 始点より前（0〜s0）は最初の値が続く
                acc = p.1 * p.0.max(0.0);
            } else {
                let a = pts[i - 1];
                acc += (a.1 + p.1) * 0.5 * (p.0 - a.0);
            }
            cum.push(acc);
        }
        Self {
            pts: pts.to_vec(),
            cum,
        }
    }

    /// ∫₀ˣ f(s) ds（x ≤ 0 なら 0）
    pub(crate) fn at(&self, x: f64) -> f64 {
        if x <= 0.0 || self.pts.is_empty() {
            return 0.0;
        }
        let p = &self.pts;
        if x <= p[0].0 {
            return p[0].1 * x;
        }
        let i = p.partition_point(|q| q.0 <= x);
        if i >= p.len() {
            let last = p[p.len() - 1];
            return self.cum[p.len() - 1] + last.1 * (x - last.0);
        }
        let a = p[i - 1];
        let y = interp(p, x);
        self.cum[i - 1] + (a.1 + y) * 0.5 * (x - a.0)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn interp_and_integral() {
        let p = [(0.0, 0.0), (100.0, 1.0), (200.0, 1.0)];
        assert_eq!(interp(&p, -5.0), 0.0);
        assert_eq!(interp(&p, 50.0), 0.5);
        assert_eq!(interp(&p, 150.0), 1.0);
        assert_eq!(interp(&p, 500.0), 1.0);
        let i = Integral::new(&p);
        assert!((i.at(100.0) - 50.0).abs() < 1e-12);
        assert!((i.at(50.0) - 12.5).abs() < 1e-12);
        assert!((i.at(250.0) - 200.0).abs() < 1e-12);
        assert_eq!(i.at(-1.0), 0.0);
    }

    #[test]
    fn validation() {
        let mut p = RunPath::flat(1000.0, Electrification::DC1500, GaugeSet::NARROW);
        assert!(p.validate().is_ok());
        p.power[0].to_m = 900.0;
        assert!(p.validate().unwrap_err().contains("終点まで届いていません"));
        p.power[0].to_m = 1000.0;
        p.limits.push(SpeedLimit {
            from_m: 10.0,
            to_m: 5.0,
            v_kmh: 40.0,
        });
        assert!(p.validate().is_err());
        p.limits.clear();
        p.elevation = vec![(10.0, 0.0), (5.0, 1.0)];
        assert!(p.validate().is_err());
        assert!(RunPath::flat(0.0, Electrification::None, GaugeSet::NARROW)
            .validate()
            .is_err());
    }
}

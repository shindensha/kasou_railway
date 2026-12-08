//! 線形制約と建設制限（03章 §3.4、T-107）。
//!
//! 違反は**エラー**（確定不可）と**警告**（確定可）に分ける。最小半径・最大勾配の超過はエラー、
//! 推奨値未満（縦曲線半径・反向曲線間の直線長・留置線の勾配）は警告。
//! 「制約無視モード」（`relaxed`）では、エラーがあっても確定できる（評価画面に記録する）。
//!
//! trace: T-107

use crate::horizontal::{ElementKind, Solved};
use crate::vertical::VerticalProfile;
use serde::{Deserialize, Serialize};

/// 線種（規格の適用範囲）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum LineClass {
    /// 本線
    Main,
    /// 副本線
    SubMain,
    /// 側線（入換・留置）
    Siding,
}

/// 線路規格（§3.4 の表。プリセット＋個別上書き）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackStandard {
    /// 最小曲線半径 [m]：本線・副本線・側線
    pub min_radius_m: [f64; 3],
    /// 最大勾配（比）：本線・副本線・側線
    pub max_grade: [f64; 3],
    /// 駅部の最大勾配（比）
    pub station_max_grade: f64,
    /// 留置に使う側線の推奨勾配（比。超えると警告）
    pub siding_recommended_grade: f64,
    /// 最小縦曲線半径 [m]（勾配差がこれ以上のときに見る）
    pub min_rv_m: f64,
    pub rv_check_from_grade_diff: f64,
    /// 反向曲線の間の最小直線長 = 係数 × 設計速度 [m]
    pub min_tangent_per_kmh: f64,
    pub design_speed_kmh: f64,
}

impl TrackStandard {
    /// 在来線プリセット
    pub fn narrow() -> Self {
        Self {
            min_radius_m: [400.0, 200.0, 100.0],
            max_grade: [0.025, 0.025, 0.003],
            station_max_grade: 0.005,
            siding_recommended_grade: 0.001,
            min_rv_m: 2000.0,
            rv_check_from_grade_diff: 0.010,
            min_tangent_per_kmh: 0.5,
            design_speed_kmh: 100.0,
        }
    }

    fn idx(c: LineClass) -> usize {
        match c {
            LineClass::Main => 0,
            LineClass::SubMain => 1,
            LineClass::Siding => 2,
        }
    }
    pub fn min_radius(&self, c: LineClass) -> f64 {
        self.min_radius_m[Self::idx(c)]
    }
    pub fn max_grade(&self, c: LineClass) -> f64 {
        self.max_grade[Self::idx(c)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum ViolationKind {
    MinRadius,
    MaxGrade,
    MinVerticalRadius,
    ShortTangent,
    SidingGrade,
}

/// 違反。値と上限は表示用の単位（半径・長さは m、勾配は ‰）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Violation {
    pub kind: ViolationKind,
    pub from_m: f64,
    pub to_m: f64,
    pub value: f64,
    pub limit: f64,
    pub error: bool,
}

impl Violation {
    pub fn message_ja(&self) -> String {
        let at = format!("{:.0}m〜{:.0}m", self.from_m, self.to_m);
        match self.kind {
            ViolationKind::MinRadius => {
                format!(
                    "{at}：曲線半径 {:.0}m が最小半径 {:.0}m 未満です",
                    self.value, self.limit
                )
            }
            ViolationKind::MaxGrade => format!(
                "{at}：勾配 {:.1}‰ が上限 {:.1}‰ を超えています",
                self.value, self.limit
            ),
            ViolationKind::MinVerticalRadius => {
                format!(
                    "{at}：縦曲線半径 {:.0}m が推奨 {:.0}m 未満です",
                    self.value, self.limit
                )
            }
            ViolationKind::ShortTangent => {
                format!(
                    "{at}：反向曲線の間の直線 {:.0}m が推奨 {:.0}m 未満です",
                    self.value, self.limit
                )
            }
            ViolationKind::SidingGrade => {
                format!(
                    "{at}：側線の勾配 {:.1}‰ が留置の推奨 {:.1}‰ を超えています",
                    self.value, self.limit
                )
            }
        }
    }
}

/// 検査の結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConstraintReport {
    pub violations: Vec<Violation>,
    /// 制約無視モード
    pub relaxed: bool,
}

impl ConstraintReport {
    pub fn has_errors(&self) -> bool {
        self.violations.iter().any(|v| v.error)
    }
    /// 確定できるか（制約無視モードならエラーがあっても可）
    pub fn can_commit(&self) -> bool {
        self.relaxed || !self.has_errors()
    }
}

/// 数値誤差の許容（勾配の比）
const GRADE_EPS: f64 = 1e-6;

/// 平面線形と縦断線形を規格で検査する。`stations` は駅部の区間 [from, to)。
pub fn validate(
    h: &Solved,
    v: Option<&VerticalProfile>,
    std: &TrackStandard,
    class: LineClass,
    stations: &[(f64, f64)],
    relaxed: bool,
) -> ConstraintReport {
    let mut out = Vec::new();
    // 最小半径（円曲線）
    let min_r = std.min_radius(class);
    for e in &h.elements {
        if let ElementKind::Arc { k } = e.kind {
            let r = 1.0 / k.abs().max(1e-12);
            if r < min_r - 1e-6 {
                out.push(Violation {
                    kind: ViolationKind::MinRadius,
                    from_m: e.s0,
                    to_m: e.s0 + e.len,
                    value: r,
                    limit: min_r,
                    error: true,
                });
            }
        }
    }
    // 反向曲線の間の直線長
    let min_t = std.min_tangent_per_kmh * std.design_speed_kmh;
    let arcs: Vec<(usize, f64)> = h
        .elements
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e.kind {
            ElementKind::Arc { k } if k.abs() > 1e-12 => Some((i, k)),
            _ => None,
        })
        .collect();
    for w in arcs.windows(2) {
        let ((i, k1), (j, k2)) = (w[0], w[1]);
        if k1.signum() == k2.signum() {
            continue;
        }
        let between = &h.elements[i + 1..j];
        let straight: f64 = between
            .iter()
            .filter(|e| e.kind == ElementKind::Line)
            .map(|e| e.len)
            .sum();
        if straight < min_t - 1e-6 {
            let from = between.first().map(|e| e.s0).unwrap_or(h.elements[j].s0);
            out.push(Violation {
                kind: ViolationKind::ShortTangent,
                from_m: from,
                to_m: h.elements[j].s0,
                value: straight,
                limit: min_t,
                error: false,
            });
        }
    }
    if let Some(p) = v {
        let in_station = |a: f64, b: f64| stations.iter().any(|&(f, t)| a < t && b > f);
        for g in p.grades() {
            let limit = if in_station(g.from_m, g.to_m) {
                std.station_max_grade.min(std.max_grade(class))
            } else {
                std.max_grade(class)
            };
            if g.grade.abs() > limit + GRADE_EPS {
                out.push(Violation {
                    kind: ViolationKind::MaxGrade,
                    from_m: g.from_m,
                    to_m: g.to_m,
                    value: g.grade.abs() * 1000.0,
                    limit: limit * 1000.0,
                    error: true,
                });
            } else if class == LineClass::Siding && g.grade.abs() > std.siding_recommended_grade + GRADE_EPS {
                out.push(Violation {
                    kind: ViolationKind::SidingGrade,
                    from_m: g.from_m,
                    to_m: g.to_m,
                    value: g.grade.abs() * 1000.0,
                    limit: std.siding_recommended_grade * 1000.0,
                    error: false,
                });
            }
        }
        for c in p.curves() {
            if (c.i2 - c.i1).abs() >= std.rv_check_from_grade_diff - GRADE_EPS && c.rv_m < std.min_rv_m - 1e-6
            {
                out.push(Violation {
                    kind: ViolationKind::MinVerticalRadius,
                    from_m: c.from_m,
                    to_m: c.to_m,
                    value: c.rv_m,
                    limit: std.min_rv_m,
                    error: false,
                });
            }
        }
    }
    out.sort_by(|a, b| a.from_m.total_cmp(&b.from_m).then(a.kind.cmp(&b.kind)));
    ConstraintReport {
        violations: out,
        relaxed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::horizontal::{AlignSpec, HorizontalAlignment, IntersectionPoint, Transition};
    use crate::vertical::VerticalIp;
    use rail_core::geo::LonLat;

    fn ll(e_km: f64, n_km: f64) -> LonLat {
        // 東京付近で 1km ≒ 経度 0.011°、緯度 0.009°
        LonLat::new(139.7 + e_km * 0.011, 35.6 + n_km * 0.009)
    }

    fn solve(ips: Vec<IntersectionPoint>) -> Solved {
        let mut spec = AlignSpec::narrow_main();
        spec.min_radius_m = 100.0;
        HorizontalAlignment::new(ips)
            .solve(&spec)
            .unwrap_or_else(|e| panic!("{e}"))
    }

    fn vip(s: f64, z: f64, rv: Option<f64>) -> VerticalIp {
        VerticalIp {
            s_m: s,
            z_m: z,
            rv_m: rv,
            locked: false,
        }
    }

    #[test]
    fn radius_by_class() {
        let h = solve(vec![
            IntersectionPoint::auto(ll(0.0, 0.0)),
            IntersectionPoint::manual(ll(3.0, 0.0), 300.0, Transition::None),
            IntersectionPoint::auto(ll(5.0, 2.0)),
        ]);
        let std = TrackStandard::narrow();
        let main = validate(&h, None, &std, LineClass::Main, &[], false);
        assert_eq!(main.violations.len(), 1);
        let v = &main.violations[0];
        assert_eq!(v.kind, ViolationKind::MinRadius);
        assert!(v.error && (v.value - 300.0).abs() < 1e-6 && v.limit == 400.0);
        assert!(v.message_ja().contains("300m") && v.message_ja().contains("400m"));
        assert!(!main.can_commit());
        // 副本線（200m まで）なら問題なし。制約無視モードなら本線でも確定できる
        assert!(validate(&h, None, &std, LineClass::SubMain, &[], false)
            .violations
            .is_empty());
        assert!(validate(&h, None, &std, LineClass::Main, &[], true).can_commit());
    }

    #[test]
    fn short_tangent_between_reverse_curves() {
        // 左→右の S 字で、間の直線が短い
        let h = solve(vec![
            IntersectionPoint::auto(ll(0.0, 0.0)),
            IntersectionPoint::manual(ll(2.0, 0.0), 200.0, Transition::None),
            IntersectionPoint::manual(ll(2.15, 0.15), 200.0, Transition::None),
            IntersectionPoint::auto(ll(4.15, 0.15)),
        ]);
        let r = validate(&h, None, &TrackStandard::narrow(), LineClass::SubMain, &[], false);
        let t: Vec<_> = r
            .violations
            .iter()
            .filter(|v| v.kind == ViolationKind::ShortTangent)
            .collect();
        assert_eq!(t.len(), 1, "{:?}", r.violations);
        assert!(!t[0].error && t[0].value < 50.0 && t[0].limit == 50.0);
        assert!(r.can_commit(), "警告だけなら確定できる");
    }

    #[test]
    fn grades_and_vertical_curves() {
        let h = solve(vec![
            IntersectionPoint::auto(ll(0.0, 0.0)),
            IntersectionPoint::auto(ll(4.0, 0.0)),
        ]);
        let p = VerticalProfile {
            ground: vec![],
            vips: vec![
                vip(0.0, 0.0, None),
                vip(1000.0, 30.0, Some(1000.0)), // 30‰：本線 25‰ 超過。Δi=30‰ で Rv 1000m は推奨未満
                vip(2000.0, 30.0, None),
                vip(3000.0, 33.0, None), // 駅部（3‰ は 5‰ 以内）
            ],
        };
        let std = TrackStandard::narrow();
        let r = validate(&h, Some(&p), &std, LineClass::Main, &[(2000.0, 3000.0)], false);
        let kinds: Vec<_> = r.violations.iter().map(|v| (v.kind, v.error)).collect();
        assert_eq!(
            kinds,
            vec![
                (ViolationKind::MaxGrade, true),
                (ViolationKind::MinVerticalRadius, false)
            ]
        );
        assert!((r.violations[0].value - 30.0).abs() < 1e-9 && r.violations[0].limit == 25.0);
        // 駅部で 8‰ はエラー
        let mut p2 = p.clone();
        p2.vips[3].z_m = 38.0;
        let r2 = validate(&h, Some(&p2), &std, LineClass::Main, &[(2000.0, 3000.0)], false);
        assert!(r2
            .violations
            .iter()
            .any(|v| v.kind == ViolationKind::MaxGrade && v.limit == 5.0));
        // 側線：3‰ 超はエラー、1‰ 超は警告
        let side = VerticalProfile {
            ground: vec![],
            vips: vec![vip(0.0, 0.0, None), vip(1000.0, 2.0, None)],
        };
        let r3 = validate(&h, Some(&side), &std, LineClass::Siding, &[], false);
        assert_eq!(r3.violations.len(), 1);
        assert!(r3.violations[0].kind == ViolationKind::SidingGrade && !r3.violations[0].error);
    }
}

//! 制限速度の自動計算（03章 §6、T-110）。
//!
//! 位置 s ごとの制限速度を、線路の最高速度・曲線・分岐器・下り勾配・手動の制限の**最小値**で合成する。
//!
//! - 曲線：`V = √(127·R·(C + Cd)/G)` [km/h]、5km/h 単位で切り捨て。緩和曲線の区間にも円曲線の値を使う（安全側）
//! - 設定カント：`C = min(α·Ceq, Cmax)`、`Ceq = G·Vd²/(127R)`。5mm 単位に丸める
//! - 分岐器の分岐側：番数の表（8番 25 … 38番 160km/h）
//! - 下り勾配の抑速：任意（例：33‰ 超の下りで 65km/h）。向きで変わる
//!
//! trace: T-110

use crate::cant::CantSpec;
use crate::horizontal::{ElementKind, Solved};
use crate::vertical::VerticalProfile;
use serde::{Deserialize, Serialize};

/// 下り勾配の抑速。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DownhillLimit {
    /// これより急な下り（比）で
    pub grade: f64,
    pub v_kmh: f64,
}

/// 制限速度の計算条件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedSpec {
    pub cant: CantSpec,
    /// 線路の最高速度 [km/h]
    pub line_max_kmh: f64,
    /// カントを決める設計速度 [km/h]
    pub design_speed_kmh: f64,
    /// 実カント = α × 均衡カント
    pub cant_ratio: f64,
    /// 許容カント不足量 [mm]（在来線 70）
    pub deficiency_mm: f64,
    /// 振子車両などの加算 [mm]（VEH-017）
    pub extra_deficiency_mm: f64,
    pub downhill: Option<DownhillLimit>,
}

impl SpeedSpec {
    pub fn narrow() -> Self {
        Self {
            cant: CantSpec::NARROW,
            line_max_kmh: 100.0,
            design_speed_kmh: 100.0,
            cant_ratio: 0.8,
            deficiency_mm: 70.0,
            extra_deficiency_mm: 0.0,
            downhill: None,
        }
    }

    /// 設定カント [mm]（5mm 単位に丸める）
    pub fn set_cant(&self, r_m: f64) -> f64 {
        let ceq = self.cant.equilibrium_cant(self.design_speed_kmh, r_m);
        let c = (ceq * self.cant_ratio).min(self.cant.max_cant_mm).max(0.0);
        (c / 5.0).round() * 5.0
    }

    /// 曲線の制限速度 [km/h]
    pub fn curve_speed(&self, r_m: f64) -> f64 {
        curve_speed(
            r_m,
            self.set_cant(r_m),
            self.deficiency_mm + self.extra_deficiency_mm,
            self.cant.gauge_eff_mm,
        )
    }
}

/// 曲線の制限速度：`√(127·R·(C+Cd)/G)` を 5km/h 単位で切り捨て。
pub fn curve_speed(r_m: f64, cant_mm: f64, deficiency_mm: f64, gauge_eff_mm: f64) -> f64 {
    if !(r_m > 0.0 && gauge_eff_mm > 0.0) {
        return 0.0;
    }
    let v = (127.0 * r_m * (cant_mm + deficiency_mm).max(0.0) / gauge_eff_mm).sqrt();
    (v / 5.0 + 1e-9).floor() * 5.0
}

/// 片開き分岐器の分岐側の制限速度 [km/h]（§6.2 の表。表の間の番数は小さい側の値。8番未満は 15km/h）。
pub fn switch_speed(number: u8) -> f64 {
    const TABLE: [(u8, f64); 6] = [
        (8, 25.0),
        (10, 35.0),
        (12, 45.0),
        (16, 60.0),
        (20, 70.0),
        (38, 160.0),
    ];
    TABLE
        .iter()
        .rev()
        .find(|(n, _)| number >= *n)
        .map(|(_, v)| *v)
        .unwrap_or(15.0)
}

/// 制限の理由。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum SpeedReason {
    Line,
    Curve { radius_m: f64 },
    Switch { number: u8 },
    Downhill,
    Manual,
}

/// 制限速度の区間 [from, to)。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SpeedSpan {
    pub from_m: f64,
    pub to_m: f64,
    pub v_kmh: f64,
    pub reason: SpeedReason,
}

/// 分岐器（分岐側を通る区間）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SwitchZone {
    pub from_m: f64,
    pub to_m: f64,
    pub number: u8,
    /// 制限速度の上書き [km/h]（None なら番数から、T-203）
    #[serde(default)]
    pub speed_kmh: Option<f64>,
}

/// 手動の速度制限区間。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ManualLimit {
    pub from_m: f64,
    pub to_m: f64,
    pub v_kmh: f64,
}

/// 線形に沿った制限速度。`forward` は a→b（距離が増える向き）に走るとき true。
pub fn speed_profile(
    h: &Solved,
    v: Option<&VerticalProfile>,
    spec: &SpeedSpec,
    switches: &[SwitchZone],
    manual: &[ManualLimit],
    forward: bool,
) -> Vec<SpeedSpan> {
    let total = h.total_len;
    let mut parts: Vec<SpeedSpan> = vec![SpeedSpan {
        from_m: 0.0,
        to_m: total,
        v_kmh: spec.line_max_kmh,
        reason: SpeedReason::Line,
    }];
    // 曲線：円曲線と、その前後の緩和曲線
    let els = &h.elements;
    for (i, e) in els.iter().enumerate() {
        let ElementKind::Arc { k } = e.kind else { continue };
        if k.abs() < 1e-12 {
            continue;
        }
        let r = 1.0 / k.abs();
        let mut from = e.s0;
        let mut to = e.s0 + e.len;
        if i > 0 && matches!(els[i - 1].kind, ElementKind::Clothoid { .. }) {
            from = els[i - 1].s0;
        }
        if let Some(n) = els.get(i + 1) {
            if matches!(n.kind, ElementKind::Clothoid { .. }) {
                to = n.s0 + n.len;
            }
        }
        parts.push(SpeedSpan {
            from_m: from,
            to_m: to,
            v_kmh: spec.curve_speed(r),
            reason: SpeedReason::Curve { radius_m: r },
        });
    }
    for s in switches {
        parts.push(SpeedSpan {
            from_m: s.from_m,
            to_m: s.to_m,
            v_kmh: s.speed_kmh.unwrap_or_else(|| switch_speed(s.number)),
            reason: SpeedReason::Switch { number: s.number },
        });
    }
    if let (Some(p), Some(d)) = (v, spec.downhill) {
        for g in p.grades() {
            let down = if forward { -g.grade } else { g.grade };
            if down > d.grade {
                parts.push(SpeedSpan {
                    from_m: g.from_m,
                    to_m: g.to_m,
                    v_kmh: d.v_kmh,
                    reason: SpeedReason::Downhill,
                });
            }
        }
    }
    for m in manual {
        parts.push(SpeedSpan {
            from_m: m.from_m,
            to_m: m.to_m,
            v_kmh: m.v_kmh,
            reason: SpeedReason::Manual,
        });
    }
    envelope(&parts, total)
}

/// 区間の集合から、各位置の最小値の包絡を作る。同じ値・同じ理由の隣り合う区間はつなぐ。
fn envelope(parts: &[SpeedSpan], total: f64) -> Vec<SpeedSpan> {
    let mut cuts: Vec<f64> = parts
        .iter()
        .flat_map(|p| [p.from_m.clamp(0.0, total), p.to_m.clamp(0.0, total)])
        .chain([0.0, total])
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut out: Vec<SpeedSpan> = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let mid = (a + b) / 2.0;
        // 同じ値なら先に足したもの（線路 → 曲線 → 分岐器 → 勾配 → 手動）を理由にする
        let best =
            parts
                .iter()
                .filter(|p| p.from_m <= mid && mid < p.to_m)
                .fold(None::<&SpeedSpan>, |acc, p| match acc {
                    Some(x) if x.v_kmh <= p.v_kmh => Some(x),
                    _ => Some(p),
                });
        let Some(best) = best else { continue };
        match out.last_mut() {
            Some(last)
                if last.v_kmh == best.v_kmh && last.reason == best.reason && (last.to_m - a).abs() < 1e-9 =>
            {
                last.to_m = b
            }
            _ => out.push(SpeedSpan {
                from_m: a,
                to_m: b,
                v_kmh: best.v_kmh,
                reason: best.reason,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::horizontal::{AlignSpec, HorizontalAlignment, IntersectionPoint, Transition};
    use crate::vertical::VerticalIp;
    use rail_core::geo::LonLat;

    #[test]
    fn golden_curve_speed() {
        // §6.1 の例：R=600、C=90、Cd=70、G=1120 → √10885.7 ≈ 104.3 → 100km/h
        assert_eq!(curve_speed(600.0, 90.0, 70.0, 1120.0), 100.0);
        // R=400、C=105、Cd=70 → √(127·400·175/1120) = √7937.5 ≈ 89.1 → 85
        assert_eq!(curve_speed(400.0, 105.0, 70.0, 1120.0), 85.0);
        // ちょうど 5 の倍数になる値は切り捨てない：R=1120/127·(100²)/(C+Cd)…（V=100 になる R）
        let r = 100.0_f64.powi(2) * 1120.0 / (127.0 * 160.0);
        assert_eq!(curve_speed(r, 90.0, 70.0, 1120.0), 100.0);
        // 振子車両（Cd を加算）は速くなる
        assert_eq!(curve_speed(400.0, 105.0, 120.0, 1120.0), 100.0);
        assert_eq!(curve_speed(0.0, 105.0, 70.0, 1120.0), 0.0);
    }

    #[test]
    fn set_cant_rounding() {
        let s = SpeedSpec::narrow();
        // R=600、Vd=100：Ceq = 1120·10000/(127·600) ≈ 147.0、×0.8 = 117.6 → 上限 105
        assert_eq!(s.set_cant(600.0), 105.0);
        // R=2000：Ceq ≈ 44.1、×0.8 = 35.3 → 35
        assert_eq!(s.set_cant(2000.0), 35.0);
        assert_eq!(s.curve_speed(600.0), 105.0); // √(127·600·175/1120)=√11906 ≈ 109.1 → 105
    }

    #[test]
    fn switch_table() {
        assert_eq!(switch_speed(8), 25.0);
        assert_eq!(switch_speed(10), 35.0);
        assert_eq!(switch_speed(12), 45.0);
        assert_eq!(switch_speed(14), 45.0);
        assert_eq!(switch_speed(16), 60.0);
        assert_eq!(switch_speed(20), 70.0);
        assert_eq!(switch_speed(38), 160.0);
        assert_eq!(switch_speed(6), 15.0);
    }

    fn ll(e_km: f64, n_km: f64) -> LonLat {
        LonLat::new(139.7 + e_km * 0.011, 35.6 + n_km * 0.009)
    }

    #[test]
    fn envelope_along_alignment() {
        let h = HorizontalAlignment::new(vec![
            IntersectionPoint::auto(ll(0.0, 0.0)),
            IntersectionPoint::manual(ll(3.0, 0.0), 400.0, Transition::Auto),
            IntersectionPoint::auto(ll(5.0, 2.0)),
        ])
        .solve(&AlignSpec::narrow_main())
        .unwrap_or_else(|e| panic!("{e}"));
        let spec = SpeedSpec {
            downhill: Some(DownhillLimit {
                grade: 0.033,
                v_kmh: 65.0,
            }),
            ..SpeedSpec::narrow()
        };
        let total = h.total_len;
        let prof = VerticalProfile {
            ground: vec![],
            vips: vec![
                VerticalIp {
                    s_m: 0.0,
                    z_m: 40.0,
                    rv_m: None,
                    locked: false,
                },
                VerticalIp {
                    s_m: 1000.0,
                    z_m: 0.0,
                    rv_m: None,
                    locked: false,
                }, // 40‰ の下り
                VerticalIp {
                    s_m: total,
                    z_m: 0.0,
                    rv_m: None,
                    locked: false,
                },
            ],
        };
        let sw = [SwitchZone {
            speed_kmh: None,
            from_m: total - 100.0,
            to_m: total - 50.0,
            number: 10,
        }];
        let man = [ManualLimit {
            from_m: 1500.0,
            to_m: 1600.0,
            v_kmh: 95.0,
        }];
        let fwd = speed_profile(&h, Some(&prof), &spec, &sw, &man, true);
        // 区間が切れ目なく全体を覆う
        assert_eq!(fwd[0].from_m, 0.0);
        assert!((fwd.last().map(|s| s.to_m).unwrap_or(0.0) - total).abs() < 1e-9);
        for w in fwd.windows(2) {
            assert!((w[0].to_m - w[1].from_m).abs() < 1e-9);
        }
        let at = |s: f64, p: &[SpeedSpan]| p.iter().find(|x| x.from_m <= s && s < x.to_m).copied();
        assert_eq!(
            at(500.0, &fwd).map(|x| (x.v_kmh, x.reason)),
            Some((65.0, SpeedReason::Downhill))
        );
        assert_eq!(at(1550.0, &fwd).map(|x| x.v_kmh), Some(95.0));
        assert_eq!(
            at(total - 75.0, &fwd).map(|x| x.reason),
            Some(SpeedReason::Switch { number: 10 })
        );
        // 曲線（R=400 → 85km/h）は緩和曲線を含む区間にかかる
        let c = h.curves[0];
        let arc = fwd
            .iter()
            .find(|x| matches!(x.reason, SpeedReason::Curve { .. }))
            .copied();
        let Some(arc) = arc else { panic!("{fwd:?}") };
        assert_eq!(arc.v_kmh, 85.0);
        assert!(
            (arc.to_m - arc.from_m - c.total_len).abs() < 1e-6,
            "{arc:?} {c:?}"
        );
        // 逆向きでは 40‰ は上りなので抑速しない
        let back = speed_profile(&h, Some(&prof), &spec, &sw, &man, false);
        assert_eq!(at(500.0, &back).map(|x| x.reason), Some(SpeedReason::Line));
    }
}

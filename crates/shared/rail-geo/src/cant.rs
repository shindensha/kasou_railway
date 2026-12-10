//! カント・カント不足量・緩和曲線長（03章 §3.2、§6.1）。
//!
//! 係数はゲームの既定値で、実在の基準に寄せた値（OI-09：設定で変更可、既定は実在の数値に寄せる）。

use serde::{Deserialize, Serialize};

/// カントと緩和曲線の規格。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CantSpec {
    /// 計算に使う左右レールの間隔 [mm]（軌間 1067mm なら約 1120mm、1435mm なら約 1500mm）
    pub gauge_eff_mm: f64,
    /// 最大カント [mm]
    pub max_cant_mm: f64,
    /// 緩和曲線長の係数：L ≥ max(k1·C, k2·C·V, k3·Cd·V)
    pub k1: f64,
    pub k2: f64,
    pub k3: f64,
}

impl CantSpec {
    /// 在来線（軌間 1067mm）
    pub const NARROW: CantSpec = CantSpec {
        gauge_eff_mm: 1120.0,
        max_cant_mm: 105.0,
        k1: 0.40,
        k2: 0.009,
        k3: 0.009,
    };
    /// 標準軌（1435mm）
    pub const STANDARD: CantSpec = CantSpec {
        gauge_eff_mm: 1500.0,
        max_cant_mm: 200.0,
        k1: 0.40,
        k2: 0.009,
        k3: 0.009,
    };

    /// 均衡カント [mm]：C = G·V²/(127·R)
    pub fn equilibrium_cant(&self, v_kmh: f64, r_m: f64) -> f64 {
        if r_m <= 0.0 {
            return 0.0;
        }
        self.gauge_eff_mm * v_kmh * v_kmh / (127.0 * r_m)
    }

    /// 設定するカント（均衡カントを最大カントで頭打ち）と、カント不足量 [mm]。
    pub fn cant_and_deficiency(&self, v_kmh: f64, r_m: f64) -> (f64, f64) {
        let ceq = self.equilibrium_cant(v_kmh, r_m);
        let c = ceq.min(self.max_cant_mm);
        (c, (ceq - c).max(0.0))
    }

    /// 緩和曲線長 [m]（5m 単位に切り上げ）。
    pub fn transition_length(&self, v_kmh: f64, r_m: f64) -> f64 {
        let (c, cd) = self.cant_and_deficiency(v_kmh, r_m);
        let l = (self.k1 * c).max(self.k2 * c * v_kmh).max(self.k3 * cd * v_kmh);
        (l / 5.0).ceil() * 5.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cant_values() {
        let s = CantSpec::NARROW;
        // R=400m、V=85km/h：Ceq = 1120·85²/(127·400) ≈ 159.3mm → 105mm で頭打ち、不足 54.3mm
        let (c, cd) = s.cant_and_deficiency(85.0, 400.0);
        assert_eq!(c, 105.0);
        assert!((cd - 54.3).abs() < 0.1, "{cd}");
        // L = max(0.4·105, 0.009·105·85, 0.009·54.3·85) = max(42, 80.3, 41.5) = 80.3 → 85m
        assert_eq!(s.transition_length(85.0, 400.0), 85.0);
        assert_eq!(s.transition_length(0.0, 400.0), 0.0);
        assert_eq!(s.equilibrium_cant(100.0, 0.0), 0.0);
    }
}

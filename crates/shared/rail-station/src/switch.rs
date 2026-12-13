//! 分岐器の属性（04章 §2.3、STN-004、T-203）。
//!
//! 番数から制限速度の既定値（rail-geo と同じ表）とリード長（概算）を決める。開き方向は
//! 線形から求める。制限速度は手動で上書きできる（上書きがなければ既定値）。
//!
//! trace: T-203

use serde::{Deserialize, Serialize};

/// 開き方向（先端から分岐器を見て、反位側がどちらへ分かれるか）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hand {
    Left,
    Right,
    /// 両開き（ほぼ対称）
    Symmetric,
}

impl Hand {
    /// 先端から見た定位側・反位側の向き（単位ベクトル）から開き方向を求める。
    pub fn from_dirs(normal: (f64, f64), reverse: (f64, f64)) -> Hand {
        let cross = normal.0 * reverse.1 - normal.1 * reverse.0;
        let dot = normal.0 * reverse.0 + normal.1 * reverse.1;
        let ang = cross.atan2(dot).to_degrees();
        if ang.abs() < 0.5 {
            Hand::Symmetric
        } else if ang > 0.0 {
            Hand::Left
        } else {
            Hand::Right
        }
    }

    pub fn label_ja(self) -> &'static str {
        match self {
            Hand::Left => "左開き",
            Hand::Right => "右開き",
            Hand::Symmetric => "両開き",
        }
    }
}

/// 分岐側の制限速度の既定値 [km/h]（番数から。線形の制限速度と同じ表、rail-geo の `switch_speed`）。
pub fn default_speed_kmh(number: u8) -> f64 {
    rail_geo::speed::switch_speed(number)
}

/// リード長の概算 [m]（分岐器の前端から轍叉の理論交点まで。1067mm の片開きで約 2.2·N m）。
pub fn lead_len_m(number: u8) -> f64 {
    2.2 * f64::from(number)
}

/// 画面に出す分岐器の属性。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SwitchInfo {
    pub number: u8,
    pub hand: Hand,
    pub lead_len_m: f64,
    /// 番数からの既定の制限速度
    pub default_speed_kmh: f64,
    /// 手動で上書きした制限速度
    pub speed_override_kmh: Option<f64>,
}

impl SwitchInfo {
    pub fn new(number: u8, hand: Hand, speed_override_kmh: Option<f64>) -> Self {
        Self {
            number,
            hand,
            lead_len_m: lead_len_m(number),
            default_speed_kmh: default_speed_kmh(number),
            speed_override_kmh,
        }
    }

    /// 使う制限速度（上書きがあればそれ）。
    pub fn speed_kmh(&self) -> f64 {
        self.speed_override_kmh.unwrap_or(self.default_speed_kmh)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn number_sets_default_speed() {
        // T-203 の受け入れ条件：番数から制限速度の既定値が決まる
        for (n, v) in [
            (6, 15.0),
            (8, 25.0),
            (10, 35.0),
            (12, 45.0),
            (14, 45.0),
            (16, 60.0),
            (20, 70.0),
            (38, 160.0),
        ] {
            assert_eq!(SwitchInfo::new(n, Hand::Left, None).speed_kmh(), v, "{n} 番");
        }
        let s = SwitchInfo::new(12, Hand::Right, Some(40.0));
        assert_eq!(s.speed_kmh(), 40.0);
        assert_eq!(s.default_speed_kmh, 45.0);
        assert!((s.lead_len_m - 26.4).abs() < 1e-9);
    }

    #[test]
    fn hand_from_geometry() {
        let n = (1.0, 0.0);
        let a = 0.1f64;
        assert_eq!(Hand::from_dirs(n, (a.cos(), a.sin())), Hand::Left);
        assert_eq!(Hand::from_dirs(n, (a.cos(), -a.sin())), Hand::Right);
        assert_eq!(Hand::from_dirs(n, n), Hand::Symmetric);
    }
}

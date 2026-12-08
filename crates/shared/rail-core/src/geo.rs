//! 経緯度と線形参照（02章 §6）。位置は線形参照で統一し、地理座標は表示・地形計算にだけ使う。

use crate::units::Meters;
use serde::{Deserialize, Serialize};

/// 経度・緯度（度、WGS84/JGD2011 相当）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LonLat {
    pub lon: f64,
    pub lat: f64,
}

impl LonLat {
    pub fn new(lon: f64, lat: f64) -> Self {
        Self { lon, lat }
    }
    pub fn is_valid(&self) -> bool {
        self.lon.is_finite()
            && self.lat.is_finite()
            && (-180.0..=180.0).contains(&self.lon)
            && (-90.0..=90.0).contains(&self.lat)
    }
    /// 2点間の大円距離（球近似、半径 6,371,008.8 m）。表示・概算用。
    pub fn haversine(&self, o: &LonLat) -> Meters {
        const R: f64 = 6_371_008.8;
        let (p1, p2) = (self.lat.to_radians(), o.lat.to_radians());
        let dp = p2 - p1;
        let dl = (o.lon - self.lon).to_radians();
        let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
        // 対蹠点付近で丸め誤差により a が 1 をわずかに超えると asin が NaN になるため、0〜1 に収める
        Meters(2.0 * R * a.clamp(0.0, 1.0).sqrt().asin())
    }
}

/// 進行方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Direction {
    /// セグメントの始点→終点
    Forward,
    /// 終点→始点
    Backward,
}

impl Direction {
    pub fn reversed(self) -> Self {
        match self {
            Direction::Forward => Direction::Backward,
            Direction::Backward => Direction::Forward,
        }
    }
}

/// 線形参照：セグメントの始点からの距離と向き。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EdgeRef {
    pub segment_id: i64,
    pub offset_m: f64,
    pub direction: Direction,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn haversine_tokyo_osaka() {
        // 東京駅〜新大阪駅の直線距離はおよそ 400km
        let tokyo = LonLat::new(139.7671, 35.6812);
        let osaka = LonLat::new(135.5003, 34.7334);
        let d = tokyo.haversine(&osaka).as_km();
        assert!((395.0..405.0).contains(&d), "{d}");
        assert!(tokyo.is_valid());
        assert!(!LonLat::new(200.0, 0.0).is_valid());
        assert!(!LonLat::new(f64::NAN, 0.0).is_valid());
        // 対蹠点でも NaN にならない（半周 ≒ 20,015km）
        let d = LonLat::new(0.0, 0.0).haversine(&LonLat::new(180.0, 0.0)).as_km();
        assert!((20_000.0..20_030.0).contains(&d), "{d}");
    }

    #[test]
    fn direction_reverse() {
        assert_eq!(Direction::Forward.reversed(), Direction::Backward);
        assert_eq!(Direction::Backward.reversed().reversed(), Direction::Backward);
    }
}

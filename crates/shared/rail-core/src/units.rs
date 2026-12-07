//! 距離・速度（T-005）。距離は m（f64）、キロ程表示は「12.345km」。

use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::{Add, Sub};

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Meters(pub f64);

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MetersPerSecond(pub f64);

impl Meters {
    pub fn km(km: f64) -> Self {
        Self(km * 1000.0)
    }
    pub fn as_km(self) -> f64 {
        self.0 / 1000.0
    }
    /// キロ程表示（m 単位に丸めて「12.345km」）。
    pub fn to_kilotei(self) -> String {
        let m = self.0.round() as i64;
        let sign = if m < 0 { "-" } else { "" };
        let a = m.abs();
        format!("{sign}{}.{:03}km", a / 1000, a % 1000)
    }
    pub fn is_finite(self) -> bool {
        self.0.is_finite()
    }
}

impl fmt::Display for Meters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.1}m", self.0)
    }
}

impl Add for Meters {
    type Output = Meters;
    fn add(self, o: Meters) -> Meters {
        Meters(self.0 + o.0)
    }
}
impl Sub for Meters {
    type Output = Meters;
    fn sub(self, o: Meters) -> Meters {
        Meters(self.0 - o.0)
    }
}

impl MetersPerSecond {
    pub fn from_kmh(kmh: f64) -> Self {
        Self(kmh / 3.6)
    }
    pub fn as_kmh(self) -> f64 {
        self.0 * 3.6
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kilotei_format() {
        assert_eq!(Meters(12_345.4).to_kilotei(), "12.345km");
        assert_eq!(Meters(999.6).to_kilotei(), "1.000km");
        assert_eq!(Meters(-50.0).to_kilotei(), "-0.050km");
        assert_eq!(Meters::km(1.5).0, 1500.0);
    }

    #[test]
    fn speed_conversion() {
        let v = MetersPerSecond::from_kmh(90.0);
        assert!((v.0 - 25.0).abs() < 1e-12);
        assert!((v.as_kmh() - 90.0).abs() < 1e-12);
    }
}

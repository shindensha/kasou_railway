//! 経緯度 ⇔ 局所接平面（ENU、東・北・上）。WGS84 楕円体で厳密に変換する（高さは 0 とする）。

use rail_core::geo::LonLat;
use serde::{Deserialize, Serialize};

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
const E2: f64 = F * (2.0 - F);

fn to_ecef(p: LonLat) -> [f64; 3] {
    let (phi, lam) = (p.lat.to_radians(), p.lon.to_radians());
    let n = A / (1.0 - E2 * phi.sin().powi(2)).sqrt();
    [
        n * phi.cos() * lam.cos(),
        n * phi.cos() * lam.sin(),
        n * (1.0 - E2) * phi.sin(),
    ]
}

fn from_ecef(x: f64, y: f64, z: f64) -> LonLat {
    let lam = y.atan2(x);
    let p = (x * x + y * y).sqrt();
    let mut phi = z.atan2(p * (1.0 - E2));
    for _ in 0..6 {
        let n = A / (1.0 - E2 * phi.sin().powi(2)).sqrt();
        let h = p / phi.cos() - n;
        phi = z.atan2(p * (1.0 - E2 * n / (n + h)));
    }
    LonLat::new(lam.to_degrees(), phi.to_degrees())
}

/// 原点を決めた局所接平面。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Enu {
    pub origin: LonLat,
}

impl Enu {
    pub fn new(origin: LonLat) -> Self {
        Self { origin }
    }

    /// 経緯度 → (東, 北) [m]
    pub fn to_local(&self, p: LonLat) -> (f64, f64) {
        let o = to_ecef(self.origin);
        let q = to_ecef(p);
        let d = [q[0] - o[0], q[1] - o[1], q[2] - o[2]];
        let (phi, lam) = (self.origin.lat.to_radians(), self.origin.lon.to_radians());
        let e = -lam.sin() * d[0] + lam.cos() * d[1];
        let n = -phi.sin() * lam.cos() * d[0] - phi.sin() * lam.sin() * d[1] + phi.cos() * d[2];
        (e, n)
    }

    /// (東, 北) [m] → 経緯度（接平面上の点を楕円体面に下ろす）
    pub fn to_lonlat(&self, e: f64, n: f64) -> LonLat {
        let o = to_ecef(self.origin);
        let (phi, lam) = (self.origin.lat.to_radians(), self.origin.lon.to_radians());
        let dx = -lam.sin() * e - phi.sin() * lam.cos() * n;
        let dy = lam.cos() * e - phi.sin() * lam.sin() * n;
        let dz = phi.cos() * n;
        let (x, y, z) = (o[0] + dx, o[1] + dy, o[2] + dz);
        // 接平面上の点は楕円体の外にわずかに出るが、緯度・経度は楕円体の法線方向で決まるので高さは無視してよい
        from_ecef(x, y, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_distances() {
        let tokyo = LonLat::new(139.7671, 35.6812);
        let enu = Enu::new(tokyo);
        assert_eq!(enu.to_local(tokyo), (0.0, 0.0));
        // 東へ 0.01°（約 905m）、北へ 0.01°（約 1109m）
        let (e, n) = enu.to_local(LonLat::new(139.7771, 35.6812));
        assert!((e - 904.9).abs() < 1.0 && n.abs() < 0.2, "{e} {n}");
        let (e, n) = enu.to_local(LonLat::new(139.7671, 35.6912));
        assert!(e.abs() < 1e-6 && (n - 1109.3).abs() < 1.0, "{e} {n}");
        for (de, dn) in [(1000.0, 0.0), (0.0, -2500.0), (-7000.0, 3000.0)] {
            let p = enu.to_lonlat(de, dn);
            let (e2, n2) = enu.to_local(p);
            assert!(
                (e2 - de).abs() < 0.01 && (n2 - dn).abs() < 0.01,
                "{de},{dn} -> {e2},{n2}"
            );
        }
    }
}

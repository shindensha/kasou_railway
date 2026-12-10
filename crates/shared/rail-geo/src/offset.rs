//! 並行線（03章 §7、T-111）：中心線から線間距離だけ平行にずらした線形を作る。
//!
//! 中心線の IP の並びの各接線を `d` だけ横にずらし、隣り合うずらした接線の交点を並行線の IP にする。
//! 曲線は中心線と同心にするため、半径は `R − d·sign(交角)`（曲がる側が内側で小さくなる）を手動で指定する。
//! 緩和曲線は中心線と同じ扱い（緩和区間の線間距離はわずかにずれる。ずれは移程量の差 `L²/24·(1/R' − 1/R)`）。
//!
//! 並行線は中心線（親）から毎回作り直すので、親を編集すると追従する。
//!
//! trace: T-111

use crate::horizontal::{IntersectionPoint, RadiusMode, Solved, Transition};
use serde::Serialize;

/// 線間距離の既定 [m]（在来線 4.0、高速 4.3）
pub const TRACK_SPACING_M: f64 = 4.0;

/// 線数と線間距離から、中心線からの横のずれ（左が正）を作る。単線 [0]、複線 [+s/2, −s/2]、複々線 [+1.5s, +0.5s, −0.5s, −1.5s]。
pub fn track_offsets(count: u8, spacing_m: f64) -> Vec<f64> {
    let n = count.max(1) as usize;
    (0..n)
        .map(|i| ((n - 1) as f64 / 2.0 - i as f64) * spacing_m)
        .collect()
}

#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
pub enum OffsetError {
    #[error("IP {ip} の曲線は、内側の線の半径が {radius_m:.1} m になり作れません")]
    RadiusTooSmall { ip: usize, radius_m: f64 },
    #[error("IP {0} で線形がほぼ折り返しているため、並行線を作れません")]
    Reversal(usize),
}

/// 中心線（解いた結果 `center` と、その IP `ips`）から、`offset_m`（左が正）ずらした並行線の IP を作る。
pub fn parallel_ips(
    center: &Solved,
    ips: &[IntersectionPoint],
    offset_m: f64,
) -> Result<Vec<IntersectionPoint>, OffsetError> {
    if offset_m == 0.0 || ips.len() < 2 {
        return Ok(ips.to_vec());
    }
    let pts: Vec<(f64, f64)> = ips.iter().map(|ip| center.enu.to_local(ip.p)).collect();
    // 各区間の単位方向と左向きの法線
    let dirs: Vec<(f64, f64)> = pts
        .windows(2)
        .map(|w| {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let l = dx.hypot(dy).max(1e-12);
            (dx / l, dy / l)
        })
        .collect();
    let left = |d: (f64, f64)| (-d.1, d.0);
    let n = pts.len();
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let (x, y) = pts[k];
        let (ox, oy) = if k == 0 {
            let l = left(dirs[0]);
            (l.0 * offset_m, l.1 * offset_m)
        } else if k == n - 1 {
            let l = left(dirs[n - 2]);
            (l.0 * offset_m, l.1 * offset_m)
        } else {
            // 2本のずらした接線の交点：P + d·(n1 + n2)/(1 + n1·n2)
            let (n1, n2) = (left(dirs[k - 1]), left(dirs[k]));
            let c = 1.0 + n1.0 * n2.0 + n1.1 * n2.1;
            if c < 1e-6 {
                return Err(OffsetError::Reversal(k));
            }
            ((n1.0 + n2.0) / c * offset_m, (n1.1 + n2.1) / c * offset_m)
        };
        let p = center.enu.to_lonlat(x + ox, y + oy);
        let curve = center.curves.iter().find(|c| c.ip == k);
        let ip = match curve {
            Some(c) => {
                let r = c.radius_m - offset_m * c.deflection.signum();
                if r <= 1.0 {
                    return Err(OffsetError::RadiusTooSmall { ip: k, radius_m: r });
                }
                IntersectionPoint {
                    p,
                    radius_m: Some(r),
                    mode: RadiusMode::Manual,
                    transition: if c.transition_m > 0.0 {
                        ips[k].transition
                    } else {
                        Transition::None
                    },
                }
            }
            None => IntersectionPoint { p, ..ips[k] },
        };
        out.push(ip);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::horizontal::{AlignSpec, HorizontalAlignment};
    use rail_core::geo::LonLat;

    fn ll(e_km: f64, n_km: f64) -> LonLat {
        LonLat::new(139.7 + e_km * 0.011, 35.6 + n_km * 0.009)
    }

    #[test]
    fn offsets_for_track_counts() {
        assert_eq!(track_offsets(1, 4.0), vec![0.0]);
        assert_eq!(track_offsets(2, 4.0), vec![2.0, -2.0]);
        assert_eq!(track_offsets(4, 4.0), vec![6.0, 2.0, -2.0, -6.0]);
    }

    #[test]
    fn parallel_tracks_keep_spacing() {
        let ips = vec![
            IntersectionPoint::auto(ll(0.0, 0.0)),
            IntersectionPoint::manual(ll(3.0, 0.0), 600.0, Transition::None),
            IntersectionPoint::auto(ll(5.0, 2.0)),
        ];
        let spec = AlignSpec::narrow_main();
        let c = HorizontalAlignment::new(ips.clone())
            .solve(&spec)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(c.curves[0].deflection > 0.0, "左曲がり");
        let left = parallel_ips(&c, &ips, 2.0).unwrap_or_else(|e| panic!("{e}"));
        let right = parallel_ips(&c, &ips, -2.0).unwrap_or_else(|e| panic!("{e}"));
        // 左曲がりの内側（左）は半径が小さく、外側（右）は大きい
        assert_eq!(left[1].radius_m, Some(598.0));
        assert_eq!(right[1].radius_m, Some(602.0));
        let mut spec2 = spec.clone();
        spec2.min_radius_m = 100.0;
        let l = HorizontalAlignment::new(left)
            .solve(&spec2)
            .unwrap_or_else(|e| panic!("{e}"));
        let r = HorizontalAlignment::new(right)
            .solve(&spec2)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(l.is_valid() && r.is_valid());
        // 2本の線の間隔は、どこでもほぼ 4.0m（同心円なので円曲線の中でも一定）
        let lp = l.polyline(5.0);
        for i in (0..lp.len()).step_by(37) {
            let (x, y) = c.enu.to_local(lp[i]);
            let d = r
                .polyline(1.0)
                .iter()
                .map(|q| {
                    let (u, v) = c.enu.to_local(*q);
                    (u - x).hypot(v - y)
                })
                .fold(f64::INFINITY, f64::min);
            assert!((d - 4.0).abs() < 0.05, "点 {i} の線間 {d}");
        }
        // 内側の方が短い
        assert!(l.total_len < c.total_len && c.total_len < r.total_len);
        assert!(((r.total_len - l.total_len) - 4.0 * c.curves[0].deflection).abs() < 0.01);
    }

    #[test]
    fn too_small_radius() {
        let ips = vec![
            IntersectionPoint::auto(ll(0.0, 0.0)),
            IntersectionPoint::manual(ll(3.0, 0.0), 5.0, Transition::None),
            IntersectionPoint::auto(ll(5.0, 2.0)),
        ];
        let mut spec = AlignSpec::narrow_main();
        spec.min_radius_m = 1.0;
        let c = HorizontalAlignment::new(ips.clone())
            .solve(&spec)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(
            parallel_ips(&c, &ips, 6.0),
            Err(OffsetError::RadiusTooSmall { ip: 1, .. })
        ));
    }
}

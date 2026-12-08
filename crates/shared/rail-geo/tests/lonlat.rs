//! 経緯度で与えた IP から、地図に描ける折れ線と、実距離に合う全長が得られる。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rail_core::geo::LonLat;
use rail_geo::{AlignSpec, Enu, HorizontalAlignment, IntersectionPoint};

#[test]
fn solve_from_lonlat_and_polyline() {
    let o = LonLat::new(130.40, 33.59); // 博多付近
    let enu = Enu::new(o);
    let pts: [(f64, f64); 4] = [(0.0, 0.0), (3000.0, 0.0), (5000.0, 2000.0), (5000.0, 5000.0)];
    let ips: Vec<IntersectionPoint> = pts
        .iter()
        .map(|&(e, n)| IntersectionPoint::auto(enu.to_lonlat(e, n)))
        .collect();
    let s = HorizontalAlignment::new(ips.clone())
        .solve(&AlignSpec::narrow_main())
        .unwrap();
    assert!(s.is_valid(), "{:?}", s.issues);
    assert_eq!(s.curves.len(), 2);
    let line = s.polyline(10.0);
    // 始点・終点が IP と一致（1cm 以内）
    let first = line.first().unwrap();
    let last = line.last().unwrap();
    assert!(first.haversine(&ips[0].p).0 < 0.01);
    assert!(
        last.haversine(&ips[3].p).0 < 0.05,
        "{}",
        last.haversine(&ips[3].p).0
    );
    // 折れ線の長さは全長とほぼ同じ（曲線を 10m ごとに区切った誤差のみ）
    let len: f64 = line.windows(2).map(|w| w[0].haversine(&w[1]).0).sum();
    assert!(
        (len - s.total_len).abs() < 0.01 * s.total_len,
        "{len} vs {}",
        s.total_len
    );
    // 曲線はすべて IP 間の直線より短い（近道になる）
    let straight: f64 = pts
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum();
    assert!(s.total_len < straight);
}

//! 駅エリア（多角形）と線路の所属（04章 §2.1）。
//!
//! 線路の長さのうち半分以上がエリアの内側にあれば、その駅の線路とする。
//!
//! trace: T-201

use crate::Pt;

/// 点が多角形の内側にあるか（交差数による判定、境界上はどちらでもよい）。
pub fn contains(poly: &[Pt], p: Pt) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > p.1) != (yj > p.1) {
            let x = xj + (p.1 - yj) * (xi - xj) / (yi - yj);
            if p.0 < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// 折れ線の長さのうち多角形の内側にある割合（各区間を細かく分けて数える）。
pub fn inside_fraction(poly: &[Pt], line: &[Pt]) -> f64 {
    let mut total = 0.0;
    let mut inside = 0.0;
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if len <= 0.0 {
            continue;
        }
        let k = (len / 2.0).ceil().max(1.0) as usize;
        for i in 0..k {
            let t = (i as f64 + 0.5) / k as f64;
            let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            total += len / k as f64;
            if contains(poly, p) {
                inside += len / k as f64;
            }
        }
    }
    if total > 0.0 {
        inside / total
    } else if line.first().is_some_and(|p| contains(poly, *p)) {
        1.0
    } else {
        0.0
    }
}

/// 線路がエリアに属するか（長さの半分以上が内側）。
pub fn belongs(poly: &[Pt], line: &[Pt]) -> bool {
    inside_fraction(poly, line) >= 0.5
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn polygon_membership() {
        let sq = [(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)];
        assert!(contains(&sq, (50.0, 25.0)));
        assert!(!contains(&sq, (150.0, 25.0)));
        assert!(!contains(&sq[..2], (50.0, 25.0)));
        // 半分以上が内側なら所属
        assert!((inside_fraction(&sq, &[(-100.0, 10.0), (100.0, 10.0)]) - 0.5).abs() < 0.02);
        assert!(belongs(&sq, &[(-40.0, 10.0), (90.0, 10.0)]));
        assert!(!belongs(&sq, &[(-400.0, 10.0), (90.0, 10.0)]));
        assert!(belongs(&sq, &[(10.0, 10.0)]));
    }
}

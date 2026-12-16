//! 工場の形（多角形）の計算：面積・重心・内外判定・自己交差（F03 §2.3・§3、FT-206）。
//!
//! 面積は、多角形の重心の緯度で GRS80 楕円体の子午線曲率半径 M・卯酉線曲率半径 N を求め、
//! その点で接する平面（東 x ＝ Δλ·N·cosφ0、北 y ＝ Δφ·M）に写してから台形公式で求める。
//! 工場の大きさ（数 km まで）なら、楕円体上の面積との差は 0.01% 未満。
//!
//! trace: FT-206

/// 経度・緯度 [度]
pub type LonLat = [f64; 2];

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_222_101;

fn radii(lat_deg: f64) -> (f64, f64) {
    let e2 = F * (2.0 - F);
    let s = lat_deg.to_radians().sin();
    let w = (1.0 - e2 * s * s).sqrt();
    let n = A / w;
    let m = A * (1.0 - e2) / (w * w * w);
    (m, n)
}

/// 平均の点（重心の近似の基準）。
fn mean(poly: &[LonLat]) -> LonLat {
    let n = poly.len().max(1) as f64;
    let (x, y) = poly.iter().fold((0.0, 0.0), |(x, y), p| (x + p[0], y + p[1]));
    [x / n, y / n]
}

/// 基準点 `o` で接する平面へ写す [m]。
pub fn to_plane(o: LonLat, p: LonLat) -> [f64; 2] {
    let (m, n) = radii(o[1]);
    [
        (p[0] - o[0]).to_radians() * n * o[1].to_radians().cos(),
        (p[1] - o[1]).to_radians() * m,
    ]
}

/// [`to_plane`] の逆。
pub fn from_plane(o: LonLat, q: [f64; 2]) -> LonLat {
    let (m, n) = radii(o[1]);
    [
        o[0] + (q[0] / (n * o[1].to_radians().cos())).to_degrees(),
        o[1] + (q[1] / m).to_degrees(),
    ]
}

fn signed_area_plane(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    let mut s = 0.0;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        s += a[0] * b[1] - b[0] * a[1];
    }
    s / 2.0
}

/// 多角形の面積 [m²]（頂点の向きによらず正）。閉じた形でも、最後の点を省いた形でもよい。
pub fn area_m2(poly: &[LonLat]) -> f64 {
    let poly = open(poly);
    if poly.len() < 3 {
        return 0.0;
    }
    let o = mean(poly);
    let pts: Vec<[f64; 2]> = poly.iter().map(|p| to_plane(o, *p)).collect();
    signed_area_plane(&pts).abs()
}

/// 最後の点が最初の点と同じなら除く。
fn open(poly: &[LonLat]) -> &[LonLat] {
    match (poly.first(), poly.last()) {
        (Some(a), Some(b)) if poly.len() > 1 && a == b => &poly[..poly.len() - 1],
        _ => poly,
    }
}

/// 多角形の重心（面積の重心）。面積が 0 なら頂点の平均。
pub fn centroid(poly: &[LonLat]) -> LonLat {
    let poly = open(poly);
    let o = mean(poly);
    let pts: Vec<[f64; 2]> = poly.iter().map(|p| to_plane(o, *p)).collect();
    let a = signed_area_plane(&pts);
    if poly.len() < 3 || a.abs() < 1e-9 {
        return o;
    }
    let n = pts.len();
    let (mut cx, mut cy) = (0.0, 0.0);
    for i in 0..n {
        let p = pts[i];
        let q = pts[(i + 1) % n];
        let c = p[0] * q[1] - q[0] * p[1];
        cx += (p[0] + q[0]) * c;
        cy += (p[1] + q[1]) * c;
    }
    from_plane(o, [cx / (6.0 * a), cy / (6.0 * a)])
}

/// 点が多角形の内側にあるか（交差数）。
pub fn contains(poly: &[LonLat], p: LonLat) -> bool {
    let poly = open(poly);
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (poly[i][0], poly[i][1]);
        let (xj, yj) = (poly[j][0], poly[j][1]);
        if (yi > p[1]) != (yj > p[1]) {
            let x = xj + (p[1] - yj) * (xi - xj) / (yi - yj);
            if p[0] < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn orient(a: LonLat, b: LonLat, c: LonLat) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn segments_cross(a: LonLat, b: LonLat, c: LonLat, d: LonLat) -> bool {
    let d1 = orient(c, d, a);
    let d2 = orient(c, d, b);
    let d3 = orient(a, b, c);
    let d4 = orient(a, b, d);
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// 辺どうしが交わる（隣り合う辺を除く）なら true。
pub fn self_intersects(poly: &[LonLat]) -> bool {
    let poly = open(poly);
    let n = poly.len();
    if n < 4 {
        return false;
    }
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        for j in i + 1..n {
            // 隣り合う辺（共有する頂点）は除く
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            let (c, d) = (poly[j], poly[(j + 1) % n]);
            if segments_cross(a, b, c, d) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 東西・南北 `w`×`h` m の長方形（中心 `c`）。
    fn rect(c: LonLat, w: f64, h: f64) -> Vec<LonLat> {
        [[-w, -h], [w, -h], [w, h], [-w, h]]
            .iter()
            .map(|q| from_plane(c, [q[0] / 2.0, q[1] / 2.0]))
            .collect()
    }

    #[test]
    fn area_of_rectangles_and_triangles() {
        // 東京湾岸（北緯 35.5°）の 500 m × 400 m ＝ 200,000 m²
        let r = rect([139.8, 35.5], 500.0, 400.0);
        assert!((area_m2(&r) - 200_000.0).abs() < 1.0, "{}", area_m2(&r));
        // 北海道（北緯 43°）の 2 km × 1 km、閉じた形でも同じ
        let mut r2 = rect([141.6, 43.0], 2_000.0, 1_000.0);
        assert!((area_m2(&r2) / 2_000_000.0 - 1.0).abs() < 1e-4);
        r2.push(r2[0]);
        assert!((area_m2(&r2) / 2_000_000.0 - 1.0).abs() < 1e-4);
        // 経緯度で 0.01° 四方（北緯 35°）：GRS80 の楕円体の面積 ≒ 1,014,8xx m²
        // （子午線の 0.01° ≒ 1,109.4 m、緯線の 0.01° ≒ 913.3 m）
        let sq = vec![[139.0, 35.0], [139.01, 35.0], [139.01, 35.01], [139.0, 35.01]];
        let a = area_m2(&sq);
        assert!((a - 1_109.4 * 913.25).abs() / a < 0.002, "{a}");
        // 向きによらない、点・線は 0
        let mut rev = sq.clone();
        rev.reverse();
        assert!((area_m2(&rev) - a).abs() < 1e-6);
        assert_eq!(area_m2(&sq[..2]), 0.0);
    }

    #[test]
    fn centroid_contains_and_self_intersection() {
        let r = rect([135.4, 34.6], 300.0, 200.0);
        let c = centroid(&r);
        assert!((c[0] - 135.4).abs() < 1e-9 && (c[1] - 34.6).abs() < 1e-9);
        assert!(contains(&r, [135.4, 34.6]));
        assert!(!contains(&r, [135.41, 34.6]));
        // L 字：重心は角の内側に寄る
        let l = vec![
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 1.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [0.0, 2.0],
        ]
        .into_iter()
        .map(|p: [f64; 2]| [139.0 + p[0] * 0.001, 35.0 + p[1] * 0.001])
        .collect::<Vec<_>>();
        let c = centroid(&l);
        assert!((c[0] - (139.0 + 0.000_833)).abs() < 2e-6, "{c:?}");
        assert!(!self_intersects(&l));
        // 蝶ネクタイ形は自己交差
        let bow = vec![[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]];
        assert!(self_intersects(&bow));
        assert!(!self_intersects(&r));
        // 平面へ写して戻す
        let p = from_plane([139.0, 35.0], to_plane([139.0, 35.0], [139.003, 35.002]));
        assert!((p[0] - 139.003).abs() < 1e-12 && (p[1] - 35.002).abs() < 1e-12);
    }
}

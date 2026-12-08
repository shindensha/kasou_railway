//! 縦断線形（03章 §3.3、T-106）。
//!
//! 地表の標高（[`GroundSample`]）と、線路の計画高（施工基面高）の変化点（[`VerticalIp`]）を**別々に**持つ。
//! 勾配は VIP から毎回計算し直す（保存しない）。縦曲線は放物線で近似する。
//!
//! - 勾配 `i = (z_{k+1} − z_k)/(s_{k+1} − s_k)`（‰ 表示は ×1000）
//! - 縦曲線長 `Lv = Rv·|Δi|`、曲線内の高さ `z(x) = z0 + i1·x + (i2−i1)·x²/(2Lv)`
//! - 自動縦断：地表を移動平均で平滑化 → 許容勾配で直線化（盛土と切土がつり合う位置）→ 間引いて VIP にする
//!
//! trace: T-106

use crate::horizontal::Solved;
use rail_core::geo::LonLat;
use serde::{Deserialize, Serialize};

/// 地表の標高。`z_m` が None なのは海・川・欠測（橋梁の判定に使う）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GroundSample {
    /// 線形の始点からの距離 [m]
    pub s_m: f64,
    pub z_m: Option<f64>,
}

/// 縦断の変化点（VIP）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VerticalIp {
    pub s_m: f64,
    /// 施工基面高 [m]
    pub z_m: f64,
    /// 縦曲線半径 [m]。None なら縦曲線を入れない
    pub rv_m: Option<f64>,
    /// 動かさない（立体交差の相手などで固定、T-109）
    #[serde(default)]
    pub locked: bool,
}

/// 縦断線形。地表と計画高は独立に保存する。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VerticalProfile {
    pub ground: Vec<GroundSample>,
    pub vips: Vec<VerticalIp>,
}

/// 縦断の規格と自動生成の設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerticalSpec {
    /// 既定の縦曲線半径 [m]
    pub default_rv_m: f64,
    /// 勾配差がこれ未満なら縦曲線を省く（比。0.010＝10‰）
    pub omit_curve_below: f64,
    /// 最大勾配（比）
    pub max_grade: f64,
    /// 駅部の最大勾配（比）
    pub station_max_grade: f64,
    /// 地表の平滑化の窓 [m]
    pub smooth_window_m: f64,
    /// 地表を測る間隔 [m]
    pub sample_step_m: f64,
    /// 間引きの許容差 [m]
    pub simplify_tol_m: f64,
}

impl VerticalSpec {
    /// 在来線・本線の既定（最大 25‰、駅部 5‰、縦曲線 2,000m）
    pub fn narrow_main() -> Self {
        Self {
            default_rv_m: 2000.0,
            omit_curve_below: 0.010,
            max_grade: 0.025,
            station_max_grade: 0.005,
            smooth_window_m: 200.0,
            sample_step_m: 20.0,
            simplify_tol_m: 0.5,
        }
    }
}

/// VIP 間の勾配。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct GradeSpan {
    pub from_m: f64,
    pub to_m: f64,
    /// 勾配（比。上りが正）
    pub grade: f64,
}

impl GradeSpan {
    pub fn permil(&self) -> f64 {
        self.grade * 1000.0
    }
}

/// 縦曲線。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct VerticalCurve {
    pub vip: usize,
    pub from_m: f64,
    pub to_m: f64,
    pub i1: f64,
    pub i2: f64,
    pub rv_m: f64,
    pub lv_m: f64,
}

/// 縦断の形の問題（エラー）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum ProfileIssue {
    /// VIP が距離の順に並んでいない、または同じ位置にある
    NotIncreasing { vip: usize },
    /// 縦曲線が隣の縦曲線や端点と重なる
    CurveOverlap { vip: usize },
    /// 高さ・半径が数でない
    InvalidValue { vip: usize },
}

impl ProfileIssue {
    pub fn message_ja(&self) -> String {
        match self {
            ProfileIssue::NotIncreasing { vip } => {
                format!("VIP {} の位置が前の VIP より先にありません", vip + 1)
            }
            ProfileIssue::CurveOverlap { vip } => {
                format!(
                    "VIP {} の縦曲線が隣と重なっています（縦曲線半径を小さくするか VIP を離してください）",
                    vip + 1
                )
            }
            ProfileIssue::InvalidValue { vip } => {
                format!("VIP {} の高さか縦曲線半径が正しくありません", vip + 1)
            }
        }
    }
}

/// 平面線形に沿って地表の標高を測る（始点・終点を含む）。`elev` は経緯度から標高を返す。
pub fn sample_ground<E>(
    h: &Solved,
    step_m: f64,
    mut elev: impl FnMut(LonLat) -> Result<Option<f64>, E>,
) -> Result<Vec<GroundSample>, E> {
    let step = step_m.max(1.0);
    let n = (h.total_len / step).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let s = (i as f64 * step).min(h.total_len);
        let (x, y, _) = h.pose_at(s);
        let z = elev(h.enu.to_lonlat(x, y))?.filter(|z| z.is_finite());
        out.push(GroundSample { s_m: s, z_m: z });
        if s >= h.total_len {
            break;
        }
    }
    Ok(out)
}

impl VerticalProfile {
    /// VIP 間の勾配（毎回計算し直す）。
    pub fn grades(&self) -> Vec<GradeSpan> {
        self.vips
            .windows(2)
            .map(|w| {
                let ds = w[1].s_m - w[0].s_m;
                GradeSpan {
                    from_m: w[0].s_m,
                    to_m: w[1].s_m,
                    grade: if ds > 0.0 { (w[1].z_m - w[0].z_m) / ds } else { 0.0 },
                }
            })
            .collect()
    }

    /// 縦曲線（中間の VIP で、半径が指定されているもの）。
    pub fn curves(&self) -> Vec<VerticalCurve> {
        let g = self.grades();
        let mut out = Vec::new();
        for k in 1..self.vips.len().saturating_sub(1) {
            let Some(rv) = self.vips[k].rv_m else { continue };
            let (i1, i2) = (g[k - 1].grade, g[k].grade);
            let lv = rv * (i2 - i1).abs();
            if !(lv.is_finite() && lv > 1e-6) {
                continue;
            }
            let s = self.vips[k].s_m;
            out.push(VerticalCurve {
                vip: k,
                from_m: s - lv / 2.0,
                to_m: s + lv / 2.0,
                i1,
                i2,
                rv_m: rv,
                lv_m: lv,
            });
        }
        out
    }

    /// 形の問題。
    pub fn issues(&self) -> Vec<ProfileIssue> {
        let mut out = Vec::new();
        for (k, v) in self.vips.iter().enumerate() {
            if !v.s_m.is_finite() || !v.z_m.is_finite() || v.rv_m.is_some_and(|r| !(r.is_finite() && r > 0.0))
            {
                out.push(ProfileIssue::InvalidValue { vip: k });
            }
            if k > 0 && v.s_m <= self.vips[k - 1].s_m {
                out.push(ProfileIssue::NotIncreasing { vip: k });
            }
        }
        if !out.is_empty() {
            return out;
        }
        let curves = self.curves();
        let (first, last) = match (self.vips.first(), self.vips.last()) {
            (Some(a), Some(b)) => (a.s_m, b.s_m),
            _ => return out,
        };
        for (j, c) in curves.iter().enumerate() {
            let prev_end = if j > 0 { curves[j - 1].to_m } else { first };
            let next_start = curves.get(j + 1).map(|n| n.from_m).unwrap_or(last);
            if c.from_m < prev_end - 1e-6 || c.to_m > next_start + 1e-6 {
                out.push(ProfileIssue::CurveOverlap { vip: c.vip });
            }
        }
        out
    }

    /// 距離 `s` の施工基面高。VIP が2つ未満なら None。範囲外は端の高さ。
    pub fn z_at(&self, s: f64) -> Option<f64> {
        let v = &self.vips;
        if v.len() < 2 {
            return None;
        }
        let s = s.clamp(v[0].s_m, v[v.len() - 1].s_m);
        // 縦曲線の中なら放物線
        for c in self.curves() {
            if s >= c.from_m && s <= c.to_m {
                let vip = v[c.vip];
                let z0 = vip.z_m - c.i1 * c.lv_m / 2.0;
                let x = s - c.from_m;
                return Some(z0 + c.i1 * x + (c.i2 - c.i1) * x * x / (2.0 * c.lv_m));
            }
        }
        let k = v.windows(2).position(|w| s <= w[1].s_m).unwrap_or(v.len() - 2);
        let (a, b) = (v[k], v[k + 1]);
        let ds = b.s_m - a.s_m;
        Some(if ds > 0.0 {
            a.z_m + (b.z_m - a.z_m) * (s - a.s_m) / ds
        } else {
            a.z_m
        })
    }

    /// 距離 `s` の地表標高（前後の測点で直線補間）。どちらかが None（水域など）なら None。
    pub fn ground_at(&self, s: f64) -> Option<f64> {
        let g = &self.ground;
        let first = g.first()?;
        if s <= first.s_m {
            return first.z_m;
        }
        let k = g.windows(2).position(|w| s <= w[1].s_m)?;
        let (a, b) = (g[k], g[k + 1]);
        let (za, zb) = (a.z_m?, b.z_m?);
        let ds = b.s_m - a.s_m;
        Some(if ds > 0.0 {
            za + (zb - za) * (s - a.s_m) / ds
        } else {
            za
        })
    }

    /// 地表から縦断を自動で作る（§3.3 の手順 1〜3）。`stations` は駅・分岐器の区間 [from, to)。
    pub fn auto(ground: Vec<GroundSample>, spec: &VerticalSpec, stations: &[(f64, f64)]) -> Self {
        let n = ground.len();
        if n < 2 {
            let vips = ground
                .first()
                .map(|g| {
                    vec![VerticalIp {
                        s_m: g.s_m,
                        z_m: g.z_m.unwrap_or(0.0),
                        rv_m: None,
                        locked: false,
                    }]
                })
                .unwrap_or_default();
            return Self { ground, vips };
        }
        let s: Vec<f64> = ground.iter().map(|g| g.s_m).collect();
        let filled = fill_gaps(&ground);
        let smooth = moving_average(&s, &filled, spec.smooth_window_m);
        // 区間ごとの勾配上限
        let in_station = |a: f64, b: f64| stations.iter().any(|&(f, t)| a < t && b > f);
        let limit: Vec<f64> = (0..n - 1)
            .map(|i| {
                let g = if in_station(s[i], s[i + 1]) {
                    spec.station_max_grade
                } else {
                    spec.max_grade
                };
                g * (s[i + 1] - s[i])
            })
            .collect();
        let z = grade_limited(&smooth, &limit);
        // 駅の境目は必ず残して、間を間引く
        let mut keep = vec![false; n];
        keep[0] = true;
        keep[n - 1] = true;
        for &(f, t) in stations {
            for b in [f, t] {
                if let Some(i) = s.iter().position(|&x| x >= b - 1e-9) {
                    keep[i] = true;
                }
                if let Some(i) = s.iter().rposition(|&x| x <= b + 1e-9) {
                    keep[i] = true;
                }
            }
        }
        let anchors: Vec<usize> = (0..n).filter(|&i| keep[i]).collect();
        for w in anchors.windows(2) {
            douglas_peucker(&s, &z, w[0], w[1], spec.simplify_tol_m, &mut keep);
        }
        let mut vips: Vec<VerticalIp> = (0..n)
            .filter(|&i| keep[i])
            .map(|i| VerticalIp {
                s_m: s[i],
                z_m: z[i],
                rv_m: None,
                locked: false,
            })
            .collect();
        assign_curves(&mut vips, spec);
        Self { ground, vips }
    }
}

/// 欠測（水域）を前後の有効値で直線補間する。全部欠測なら 0。
fn fill_gaps(g: &[GroundSample]) -> Vec<f64> {
    let valid: Vec<(f64, f64)> = g.iter().filter_map(|x| x.z_m.map(|z| (x.s_m, z))).collect();
    if valid.is_empty() {
        return vec![0.0; g.len()];
    }
    g.iter()
        .map(|x| {
            if let Some(z) = x.z_m {
                return z;
            }
            let after = valid.iter().find(|v| v.0 > x.s_m);
            let before = valid.iter().rev().find(|v| v.0 < x.s_m);
            match (before, after) {
                (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (x.s_m - a.0) / (b.0 - a.0),
                (Some(a), None) => a.1,
                (None, Some(b)) => b.1,
                (None, None) => 0.0,
            }
        })
        .collect()
}

/// 中心から ±窓/2 の範囲の平均（測点の間隔は不揃いでもよい）。
fn moving_average(s: &[f64], z: &[f64], window: f64) -> Vec<f64> {
    let half = window / 2.0;
    let (mut lo, mut hi, mut sum) = (0usize, 0usize, 0.0);
    let mut out = Vec::with_capacity(z.len());
    for i in 0..z.len() {
        while hi < z.len() && s[hi] <= s[i] + half {
            sum += z[hi];
            hi += 1;
        }
        while s[lo] < s[i] - half {
            sum -= z[lo];
            lo += 1;
        }
        out.push(sum / (hi - lo) as f64);
    }
    out
}

/// 隣り合う測点の高さの差を `limit[i]` 以内に収める。上側の包絡（山を削る）と下側の包絡（谷を埋める）の
/// 平均を取るので、急な区間は盛土と切土がつり合う位置を許容勾配で通る（§3.3 の「両端から伸ばした交点」）。
fn grade_limited(z: &[f64], limit: &[f64]) -> Vec<f64> {
    let n = z.len();
    let mut up = z.to_vec();
    let mut lo = z.to_vec();
    for i in 1..n {
        up[i] = up[i].min(up[i - 1] + limit[i - 1]);
        lo[i] = lo[i].max(lo[i - 1] - limit[i - 1]);
    }
    for i in (0..n - 1).rev() {
        up[i] = up[i].min(up[i + 1] + limit[i]);
        lo[i] = lo[i].max(lo[i + 1] - limit[i]);
    }
    up.iter().zip(&lo).map(|(a, b)| (a + b) / 2.0).collect()
}

/// Douglas–Peucker で `a`〜`b` の間に残す点を決める。
fn douglas_peucker(s: &[f64], z: &[f64], a: usize, b: usize, tol: f64, keep: &mut [bool]) {
    if b <= a + 1 {
        return;
    }
    let (sa, za, sb, zb) = (s[a], z[a], s[b], z[b]);
    let (mut worst, mut at) = (0.0, a);
    for i in a + 1..b {
        let line = if sb > sa {
            za + (zb - za) * (s[i] - sa) / (sb - sa)
        } else {
            za
        };
        let d = (z[i] - line).abs();
        if d > worst {
            worst = d;
            at = i;
        }
    }
    if worst > tol {
        keep[at] = true;
        douglas_peucker(s, z, a, at, tol, keep);
        douglas_peucker(s, z, at, b, tol, keep);
    }
}

/// 勾配差が閾値以上の VIP に既定の縦曲線を入れる。隣と重なる場合は収まるところまで半径を小さくする
/// （最小縦曲線半径を下回れば T-107 の検査で警告になる）。
fn assign_curves(vips: &mut [VerticalIp], spec: &VerticalSpec) {
    let n = vips.len();
    if n < 3 {
        return;
    }
    let grade = |a: &VerticalIp, b: &VerticalIp| (b.z_m - a.z_m) / (b.s_m - a.s_m);
    for k in 1..n - 1 {
        let di = (grade(&vips[k], &vips[k + 1]) - grade(&vips[k - 1], &vips[k])).abs();
        if di < spec.omit_curve_below {
            continue;
        }
        // 隣の間隔のうち使える長さ（両側に曲線がありうるなら半分ずつ）
        let left = vips[k].s_m - vips[k - 1].s_m;
        let right = vips[k + 1].s_m - vips[k].s_m;
        let left_alloc = if k == 1 { left } else { left / 2.0 };
        let right_alloc = if k == n - 2 { right } else { right / 2.0 };
        let max_lv = 2.0 * left_alloc.min(right_alloc);
        let rv = spec.default_rv_m.min(max_lv / di);
        vips[k].rv_m = Some((rv / 10.0).floor() * 10.0).filter(|r| *r > 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vip(s: f64, z: f64, rv: Option<f64>) -> VerticalIp {
        VerticalIp {
            s_m: s,
            z_m: z,
            rv_m: rv,
            locked: false,
        }
    }

    #[test]
    fn grades_and_parabola() {
        // 0→1000m で +10m（10‰）、1000→2000m で −10m（−10‰）、VIP2 に Rv=10000（Lv = 10000·0.02 = 200m）
        let p = VerticalProfile {
            ground: vec![],
            vips: vec![
                vip(0.0, 0.0, None),
                vip(1000.0, 10.0, Some(10_000.0)),
                vip(2000.0, 0.0, None),
            ],
        };
        let g = p.grades();
        assert!((g[0].permil() - 10.0).abs() < 1e-9 && (g[1].permil() + 10.0).abs() < 1e-9);
        let c = p.curves();
        assert_eq!(c.len(), 1);
        assert!((c[0].lv_m - 200.0).abs() < 1e-9 && (c[0].from_m - 900.0).abs() < 1e-9);
        let z = |s| p.z_at(s).unwrap_or(f64::NAN);
        // 曲線の始点・終点で直線と一致、VIP では Lv·|Δi|/8 = 0.5m 下がる
        assert!((z(900.0) - 9.0).abs() < 1e-9 && (z(1100.0) - 9.0).abs() < 1e-9);
        assert!((z(1000.0) - 9.5).abs() < 1e-9);
        assert!((z(500.0) - 5.0).abs() < 1e-9 && (z(-10.0) - 0.0).abs() < 1e-9);
        assert!(p.issues().is_empty());
    }

    #[test]
    fn recalculates_grade_after_edit() {
        let mut p = VerticalProfile {
            ground: vec![],
            vips: vec![vip(0.0, 0.0, None), vip(1000.0, 5.0, None)],
        };
        assert!((p.grades()[0].permil() - 5.0).abs() < 1e-9);
        p.vips[1].z_m = 20.0;
        assert!((p.grades()[0].permil() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn issues() {
        let p = VerticalProfile {
            ground: vec![],
            vips: vec![
                vip(0.0, 0.0, None),
                vip(100.0, 10.0, Some(5000.0)),
                vip(200.0, 0.0, None),
            ],
        };
        // Δi = 0.2、Lv = 1000m は区間（100m）より長い
        assert_eq!(p.issues(), vec![ProfileIssue::CurveOverlap { vip: 1 }]);
        let p = VerticalProfile {
            ground: vec![],
            vips: vec![vip(0.0, 0.0, None), vip(0.0, 1.0, None)],
        };
        assert_eq!(p.issues(), vec![ProfileIssue::NotIncreasing { vip: 1 }]);
        let p = VerticalProfile {
            ground: vec![],
            vips: vec![vip(0.0, f64::NAN, None), vip(10.0, 1.0, None)],
        };
        assert_eq!(p.issues(), vec![ProfileIssue::InvalidValue { vip: 0 }]);
    }

    fn ground(f: impl Fn(f64) -> Option<f64>, len: f64, step: f64) -> Vec<GroundSample> {
        let n = (len / step) as usize;
        (0..=n)
            .map(|i| GroundSample {
                s_m: i as f64 * step,
                z_m: f(i as f64 * step),
            })
            .collect()
    }

    #[test]
    fn auto_follows_gentle_ground() {
        // 5‰ の一様な上り：そのまま地表なりの1本の勾配になる
        let g = ground(|s| Some(100.0 + 0.005 * s), 4000.0, 20.0);
        let p = VerticalProfile::auto(g, &VerticalSpec::narrow_main(), &[]);
        assert_eq!(p.vips.len(), 2, "{:?}", p.vips);
        assert!((p.grades()[0].permil() - 5.0).abs() < 0.2);
    }

    #[test]
    fn auto_limits_steep_grade() {
        // 1km で 100m 上がる崖（100‰）を 25‰ 以内に収める。盛土と切土がつり合う（中点を通る）
        let g = ground(
            |s| {
                Some(if s < 3000.0 {
                    0.0
                } else if s < 4000.0 {
                    (s - 3000.0) * 0.1
                } else {
                    100.0
                })
            },
            7000.0,
            20.0,
        );
        let spec = VerticalSpec::narrow_main();
        let p = VerticalProfile::auto(g, &spec, &[]);
        for gs in p.grades() {
            assert!(gs.grade.abs() <= spec.max_grade + 1e-4, "{gs:?}");
        }
        let mid = p.z_at(3500.0).unwrap_or(f64::NAN);
        assert!((mid - 50.0).abs() < 2.0, "{mid}");
        assert!(p.issues().is_empty(), "{:?}", p.issues());
        // 縦曲線が入っている（勾配差 25‰ ≥ 10‰）
        assert!(!p.curves().is_empty());
        // 地表は計画高と独立に残る
        assert_eq!(p.ground.len(), 351);
        assert_eq!(p.ground_at(3500.0), Some(50.0));
    }

    #[test]
    fn auto_flattens_stations_and_bridges_water() {
        let g = ground(
            |s| {
                if (2000.0..2400.0).contains(&s) {
                    None
                } else {
                    Some(0.01 * s)
                }
            },
            5000.0,
            20.0,
        );
        let spec = VerticalSpec::narrow_main();
        let p = VerticalProfile::auto(g, &spec, &[(4000.0, 4600.0)]);
        // 駅の区間は 5‰ 以内
        for gs in p.grades() {
            if gs.from_m >= 4000.0 - 1e-6 && gs.to_m <= 4600.0 + 1e-6 {
                assert!(gs.grade.abs() <= spec.station_max_grade + 1e-4, "{gs:?}");
            }
        }
        assert!(p.vips.iter().any(|v| (v.s_m - 4000.0).abs() < 1e-6));
        // 水域は地表なし（橋梁の判定用）だが、計画高は前後をつないで連続
        assert_eq!(p.ground_at(2200.0), None);
        assert!(p.z_at(2200.0).is_some());
    }

    #[test]
    fn serde_keeps_ground_and_vips_separately() {
        let p = VerticalProfile {
            ground: vec![
                GroundSample {
                    s_m: 0.0,
                    z_m: Some(1.0),
                },
                GroundSample { s_m: 10.0, z_m: None },
            ],
            vips: vec![vip(0.0, 3.0, None), vip(10.0, 4.0, Some(2000.0))],
        };
        let j = serde_json::to_string(&p).unwrap_or_default();
        let back: VerticalProfile = serde_json::from_str(&j).unwrap_or_default();
        assert_eq!(back, p);
        assert!(!j.contains("grade"), "勾配は保存しない");
    }
}

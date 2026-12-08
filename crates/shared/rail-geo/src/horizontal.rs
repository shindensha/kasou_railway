//! 平面線形（03章 §3.2、T-105）。
//!
//! プレイヤーは IP（交点）を置き、各 IP に半径（自動または手動）と緩和曲線を持たせる。
//! ここから「直線＋緩和曲線（クロソイド）＋円曲線＋緩和曲線＋直線」の要素列を作る。
//!
//! 緩和曲線付きの曲線は厳密な級数で計算する（τ = L/2R）：
//! ```text
//! X = L(1 − τ²/10 + τ⁴/216 − …),  Y = L(τ/3 − τ³/42 + τ⁵/1320 − …)
//! 移程量 p = Y − R(1 − cos τ),  k = X − R sin τ
//! 接線長 TL = (R + p)·tan(I/2) + k,  円曲線長 CL = R·(I − 2τ)
//! ```
//! （設計書の近似式 ΔR ≈ L²/24R、TL ≈ (R+ΔR)tan(I/2) + L/2 − L³/240R² はこの級数の最初の項）

use crate::cant::CantSpec;
use crate::enu::Enu;
use rail_core::geo::LonLat;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RadiusMode {
    Auto,
    Manual,
}

/// 緩和曲線の決め方。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Transition {
    /// 緩和曲線なし（単曲線）
    None,
    /// 長さを指定 [m]
    Fixed(f64),
    /// 設計速度とカントから自動（[`CantSpec::transition_length`]）
    Auto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntersectionPoint {
    pub p: LonLat,
    /// 手動のときの半径 [m]。自動のときは計算結果の参考値（無視される）
    pub radius_m: Option<f64>,
    pub mode: RadiusMode,
    pub transition: Transition,
}

impl IntersectionPoint {
    pub fn auto(p: LonLat) -> Self {
        Self {
            p,
            radius_m: None,
            mode: RadiusMode::Auto,
            transition: Transition::Auto,
        }
    }
    pub fn manual(p: LonLat, r: f64, transition: Transition) -> Self {
        Self {
            p,
            radius_m: Some(r),
            mode: RadiusMode::Manual,
            transition,
        }
    }
}

/// 線形の規格（§3.4 の一部）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlignSpec {
    pub cant: CantSpec,
    /// 設計速度 [km/h]（緩和曲線長の自動計算に使う）
    pub design_speed_kmh: f64,
    /// 最小曲線半径 [m]（これ未満はエラー）
    pub min_radius_m: f64,
    /// 自動のときに大きい順に試す半径 [m]
    pub preferred_radii: Vec<f64>,
}

impl AlignSpec {
    /// 在来線・本線の既定（最小半径 400m、設計速度 100km/h）
    pub fn narrow_main() -> Self {
        Self {
            cant: CantSpec::NARROW,
            design_speed_kmh: 100.0,
            min_radius_m: 400.0,
            preferred_radii: vec![
                4000.0, 3000.0, 2500.0, 2000.0, 1600.0, 1400.0, 1200.0, 1000.0, 800.0, 700.0, 600.0, 500.0,
                400.0, 350.0, 300.0, 250.0, 200.0, 160.0, 120.0, 100.0,
            ],
        }
    }
}

/// 要素の種類。曲率は左曲がりを正とする [1/m]。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum ElementKind {
    Line,
    /// 曲率が k0 から k1 へ直線的に変わる（緩和曲線）
    Clothoid {
        k0: f64,
        k1: f64,
    },
    Arc {
        k: f64,
    },
}

/// 線形の要素。始点の位置と向きを持ち、`s0` は線形の始点からの距離（キロ程の元）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Element {
    pub kind: ElementKind,
    pub len: f64,
    pub s0: f64,
    pub x0: f64,
    pub y0: f64,
    pub h0: f64,
}

/// 各 IP の曲線の諸元。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CurveInfo {
    pub ip: usize,
    /// 交角（左が正）[rad]
    pub deflection: f64,
    pub radius_m: f64,
    pub transition_m: f64,
    /// 接線長 TL [m]
    pub tangent_len: f64,
    /// 円曲線長 CL [m]
    pub arc_len: f64,
    /// 緩和曲線を含む曲線全体の長さ [m]
    pub total_len: f64,
}

/// 線形の問題（エラーは確定不可、警告は確定可：§3.4）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum AlignIssue {
    /// 隣り合う曲線の接線長の和が IP 間の距離を超える（エラー）
    TangentOverlap {
        from_ip: usize,
        to_ip: usize,
        need_m: f64,
        have_m: f64,
    },
    /// 最小曲線半径未満（エラー）
    RadiusBelowMin { ip: usize, radius_m: f64, min_m: f64 },
    /// 交角が小さすぎて緩和曲線が入らない（警告：緩和曲線なしで計算した）
    TransitionDropped { ip: usize, transition_m: f64 },
    /// ほぼ折り返し（交角 170° 超）。曲線を作れない（エラー）
    Reversal { ip: usize },
}

impl AlignIssue {
    pub fn is_error(&self) -> bool {
        !matches!(self, AlignIssue::TransitionDropped { .. })
    }
    pub fn message_ja(&self) -> String {
        match self {
            AlignIssue::TangentOverlap { from_ip, to_ip, need_m, have_m } => format!(
                "IP{from_ip}〜IP{to_ip} の間が短すぎます（必要 {need_m:.1}m、実際 {have_m:.1}m）。半径を小さくするか IP を離してください"
            ),
            AlignIssue::RadiusBelowMin { ip, radius_m, min_m } => {
                format!("IP{ip} の半径 {radius_m:.0}m は最小半径 {min_m:.0}m より小さいです")
            }
            AlignIssue::TransitionDropped { ip, transition_m } => {
                format!("IP{ip} は交角が小さく、緩和曲線（{transition_m:.0}m）を入れられないため省きました")
            }
            AlignIssue::Reversal { ip } => format!("IP{ip} でほぼ折り返しています。曲線を作れません"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum AlignError {
    #[error("点が2つ以上必要です")]
    TooFewPoints,
    #[error("点 {0} の座標が正しくありません")]
    InvalidPoint(usize),
    #[error("点 {0} と前の点が重なっています")]
    DuplicatePoint(usize),
}

/// 計算結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Solved {
    pub enu: Enu,
    pub elements: Vec<Element>,
    pub curves: Vec<CurveInfo>,
    pub issues: Vec<AlignIssue>,
    pub total_len: f64,
}

impl Solved {
    /// エラーがなければ確定できる。
    pub fn is_valid(&self) -> bool {
        !self.issues.iter().any(AlignIssue::is_error)
    }

    /// 距離 `s` の位置 (東, 北) と向き [rad]。範囲外は端に丸める。
    pub fn pose_at(&self, s: f64) -> (f64, f64, f64) {
        let s = s.clamp(0.0, self.total_len);
        let el = self
            .elements
            .iter()
            .rev()
            .find(|e| e.s0 <= s + 1e-9)
            .or_else(|| self.elements.first());
        match el {
            Some(e) => eval(e, (s - e.s0).clamp(0.0, e.len)),
            None => (0.0, 0.0, 0.0),
        }
    }

    /// 描画用の折れ線（直線は端点だけ、曲線は `step_m` ごと）。
    pub fn polyline(&self, step_m: f64) -> Vec<LonLat> {
        let step = step_m.max(0.5);
        let mut out = Vec::new();
        for e in &self.elements {
            let n = match e.kind {
                ElementKind::Line => 1,
                _ => (e.len / step).ceil().max(1.0) as usize,
            };
            for i in 0..n {
                let (x, y, _) = eval(e, e.len * i as f64 / n as f64);
                out.push(self.enu.to_lonlat(x, y));
            }
        }
        let (x, y, _) = self.pose_at(self.total_len);
        out.push(self.enu.to_lonlat(x, y));
        out
    }
}

/// 要素の始点から `t` 進んだ位置と向き。
fn eval(e: &Element, t: f64) -> (f64, f64, f64) {
    match e.kind {
        ElementKind::Line => (e.x0 + t * e.h0.cos(), e.y0 + t * e.h0.sin(), e.h0),
        ElementKind::Arc { k } => {
            if k.abs() < 1e-15 {
                return (e.x0 + t * e.h0.cos(), e.y0 + t * e.h0.sin(), e.h0);
            }
            let h = e.h0 + k * t;
            (
                e.x0 + (h.sin() - e.h0.sin()) / k,
                e.y0 - (h.cos() - e.h0.cos()) / k,
                h,
            )
        }
        ElementKind::Clothoid { k0, k1 } => {
            let dk = if e.len > 0.0 { (k1 - k0) / e.len } else { 0.0 };
            let heading = |u: f64| e.h0 + k0 * u + 0.5 * dk * u * u;
            let (dx, dy) = integrate(t, &|u| {
                let h = heading(u);
                (h.cos(), h.sin())
            });
            (e.x0 + dx, e.y0 + dy, heading(t))
        }
    }
}

/// [0, t] の数値積分（5点ガウス・ルジャンドル、約 1m ごとに区切る）。
fn integrate(t: f64, f: &dyn Fn(f64) -> (f64, f64)) -> (f64, f64) {
    const X: [f64; 5] = [
        0.0,
        -0.538_469_310_105_683_1,
        0.538_469_310_105_683_1,
        -0.906_179_845_938_664,
        0.906_179_845_938_664,
    ];
    const W: [f64; 5] = [
        0.568_888_888_888_888_9,
        0.478_628_670_499_366_5,
        0.478_628_670_499_366_5,
        0.236_926_885_056_189_1,
        0.236_926_885_056_189_1,
    ];
    if t <= 0.0 {
        return (0.0, 0.0);
    }
    let n = (t.ceil() as usize).max(4);
    let h = t / n as f64;
    let (mut sx, mut sy) = (0.0, 0.0);
    for i in 0..n {
        let a = i as f64 * h;
        let mid = a + h / 2.0;
        for j in 0..5 {
            let (cx, cy) = f(mid + X[j] * h / 2.0);
            sx += W[j] * cx * h / 2.0;
            sy += W[j] * cy * h / 2.0;
        }
    }
    (sx, sy)
}

/// 緩和曲線の終点の局所座標 (X, Y)（始点で x 軸向き、左へ曲がる）。
fn spiral_end(l: f64, r: f64) -> (f64, f64) {
    if l <= 0.0 {
        return (0.0, 0.0);
    }
    let tau = l / (2.0 * r);
    let t2 = tau * tau;
    let x = l * (1.0 - t2 / 10.0 + t2 * t2 / 216.0 - t2 * t2 * t2 / 9360.0);
    let y = l * (tau / 3.0 - tau * t2 / 42.0 + tau * t2 * t2 / 1320.0 - tau * t2 * t2 * t2 / 75600.0);
    (x, y)
}

/// 接線長（緩和曲線付き）。`i` は交角の大きさ [rad]。
pub fn tangent_length(i: f64, r: f64, l: f64) -> f64 {
    let tau = l / (2.0 * r);
    let (x, y) = spiral_end(l, r);
    let p = y - r * (1.0 - tau.cos());
    let k = x - r * tau.sin();
    (r + p) * (i / 2.0).tan() + k
}

pub struct HorizontalAlignment {
    pub ips: Vec<IntersectionPoint>,
}

/// 平面座標での IP（計算の内部表現）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct LocalIp {
    pub x: f64,
    pub y: f64,
    pub radius: Option<f64>,
    pub mode: RadiusMode,
    pub transition: Transition,
}

impl HorizontalAlignment {
    pub fn new(ips: Vec<IntersectionPoint>) -> Self {
        Self { ips }
    }

    /// 線形を計算する。原点は最初の IP。
    pub fn solve(&self, spec: &AlignSpec) -> Result<Solved, AlignError> {
        if self.ips.len() < 2 {
            return Err(AlignError::TooFewPoints);
        }
        for (i, ip) in self.ips.iter().enumerate() {
            if !ip.p.is_valid() {
                return Err(AlignError::InvalidPoint(i));
            }
        }
        let enu = Enu::new(self.ips[0].p);
        let local: Vec<LocalIp> = self
            .ips
            .iter()
            .map(|ip| {
                let (x, y) = enu.to_local(ip.p);
                LocalIp {
                    x,
                    y,
                    radius: ip.radius_m,
                    mode: ip.mode,
                    transition: ip.transition,
                }
            })
            .collect();
        solve_planar(enu, &local, spec)
    }
}

pub(crate) fn solve_planar(enu: Enu, ips: &[LocalIp], spec: &AlignSpec) -> Result<Solved, AlignError> {
    let n = ips.len();
    if n < 2 {
        return Err(AlignError::TooFewPoints);
    }
    for i in 1..n {
        if (ips[i].x - ips[i - 1].x).hypot(ips[i].y - ips[i - 1].y) < 0.01 {
            return Err(AlignError::DuplicatePoint(i));
        }
    }
    let dir = |a: usize, b: usize| {
        let (dx, dy) = (ips[b].x - ips[a].x, ips[b].y - ips[a].y);
        let d = dx.hypot(dy);
        (dx / d, dy / d, d)
    };
    let mut issues = Vec::new();

    // 交角（左が正）
    let mut defl = vec![0.0; n];
    for (i, d) in defl.iter_mut().enumerate().take(n - 1).skip(1) {
        let (ax, ay, _) = dir(i - 1, i);
        let (bx, by, _) = dir(i, i + 1);
        *d = (ax * by - ay * bx).atan2(ax * bx + ay * by);
        if d.abs() > 170f64.to_radians() {
            issues.push(AlignIssue::Reversal { ip: i });
        }
    }
    let has_curve =
        |i: usize| i > 0 && i < n - 1 && defl[i].abs() > 1e-6 && defl[i].abs() <= 170f64.to_radians();

    let trans_len = |i: usize, r: f64| -> f64 {
        match ips[i].transition {
            Transition::None => 0.0,
            Transition::Fixed(l) if l.is_finite() => l.max(0.0),
            Transition::Fixed(_) => 0.0,
            Transition::Auto => spec.cant.transition_length(spec.design_speed_kmh, r),
        }
    };
    // 交角が小さく緩和曲線が入らないときは 0 にする（L/R < |I| が必要）
    let effective_l = |i: usize, r: f64| -> f64 {
        let l = trans_len(i, r);
        if l / r < defl[i].abs() * 0.999 {
            l
        } else {
            0.0
        }
    };
    let tl = |i: usize, r: f64| -> f64 {
        if has_curve(i) {
            tangent_length(defl[i].abs(), r, effective_l(i, r))
        } else {
            0.0
        }
    };

    // 半径：手動はそのまま、自動は大きい順に試す
    let radii_list: Vec<f64> = {
        let mut v = spec.preferred_radii.clone();
        v.sort_by(|a, b| b.total_cmp(a));
        v.dedup();
        if v.is_empty() {
            v.push(spec.min_radius_m.max(1.0));
        }
        v
    };
    let mut idx = vec![0usize; n]; // 自動の IP が radii_list のどれを使っているか
    let mut radius = vec![0.0; n];
    for i in 0..n {
        radius[i] = match ips[i].mode {
            RadiusMode::Manual => ips[i]
                .radius
                .filter(|r| r.is_finite())
                .unwrap_or(spec.min_radius_m)
                .max(1.0),
            RadiusMode::Auto => radii_list[0],
        };
    }
    // 隣り合う接線長の和が IP 間に収まるまで、自動の IP の半径を下げる（決定論的な順序）
    for _round in 0..(radii_list.len() * n + 1) {
        let mut changed = false;
        for j in 0..n - 1 {
            let (_, _, d) = dir(j, j + 1);
            let need = tl(j, radius[j]) + tl(j + 1, radius[j + 1]);
            if need <= d + 1e-9 {
                continue;
            }
            // 接線長が大きい方（同じなら前の IP）の自動半径を1段下げる
            let cands = [j, j + 1];
            let mut pick: Option<usize> = None;
            for &c in &cands {
                if has_curve(c) && ips[c].mode == RadiusMode::Auto && idx[c] + 1 < radii_list.len() {
                    pick = match pick {
                        Some(p) if tl(p, radius[p]) >= tl(c, radius[c]) => Some(p),
                        _ => Some(c),
                    };
                }
            }
            if let Some(c) = pick {
                idx[c] += 1;
                radius[c] = radii_list[idx[c]];
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // 判定と曲線の諸元
    let mut curves = Vec::new();
    for i in 0..n {
        if !has_curve(i) {
            continue;
        }
        let r = radius[i];
        if r < spec.min_radius_m - 1e-9 {
            issues.push(AlignIssue::RadiusBelowMin {
                ip: i,
                radius_m: r,
                min_m: spec.min_radius_m,
            });
        }
        let l_req = trans_len(i, r);
        let l = effective_l(i, r);
        if l_req > 0.0 && l == 0.0 {
            issues.push(AlignIssue::TransitionDropped {
                ip: i,
                transition_m: l_req,
            });
        }
        let i_abs = defl[i].abs();
        let arc = r * (i_abs - l / r);
        curves.push(CurveInfo {
            ip: i,
            deflection: defl[i],
            radius_m: r,
            transition_m: l,
            tangent_len: tl(i, r),
            arc_len: arc,
            total_len: arc + 2.0 * l,
        });
    }
    for j in 0..n - 1 {
        let (_, _, d) = dir(j, j + 1);
        let need = tl(j, radius[j]) + tl(j + 1, radius[j + 1]);
        if need > d + 1e-6 {
            issues.push(AlignIssue::TangentOverlap {
                from_ip: j,
                to_ip: j + 1,
                need_m: need,
                have_m: d,
            });
        }
    }

    // 要素列を作る
    let mut elements = Vec::new();
    let mut s = 0.0;
    let (mut cx, mut cy) = (ips[0].x, ips[0].y);
    let push =
        |els: &mut Vec<Element>, s: &mut f64, kind: ElementKind, len: f64, x0: f64, y0: f64, h0: f64| {
            if len > 1e-9 {
                els.push(Element {
                    kind,
                    len,
                    s0: *s,
                    x0,
                    y0,
                    h0,
                });
                *s += len;
            }
        };
    let mut curve_idx = 0;
    for i in 1..n - 1 {
        if let Some(c) = curves.get(curve_idx).filter(|c| c.ip == i) {
            curve_idx += 1;
            let (ax, ay, _) = dir(i - 1, i);
            let (bx, by, _) = dir(i, i + 1);
            let h_in = ay.atan2(ax);
            let (tsx, tsy) = (ips[i].x - c.tangent_len * ax, ips[i].y - c.tangent_len * ay);
            let line_len = ((tsx - cx) * ax + (tsy - cy) * ay).max(0.0);
            push(&mut elements, &mut s, ElementKind::Line, line_len, cx, cy, h_in);
            let k = c.deflection.signum() / c.radius_m;
            let mut st = (tsx, tsy, h_in);
            if c.transition_m > 0.0 {
                let e = Element {
                    kind: ElementKind::Clothoid { k0: 0.0, k1: k },
                    len: c.transition_m,
                    s0: s,
                    x0: st.0,
                    y0: st.1,
                    h0: st.2,
                };
                elements.push(e);
                s += e.len;
                st = eval(&e, e.len);
            }
            let arc_e = Element {
                kind: ElementKind::Arc { k },
                len: c.arc_len,
                s0: s,
                x0: st.0,
                y0: st.1,
                h0: st.2,
            };
            if arc_e.len > 1e-9 {
                elements.push(arc_e);
                s += arc_e.len;
                st = eval(&arc_e, arc_e.len);
            }
            if c.transition_m > 0.0 {
                let e = Element {
                    kind: ElementKind::Clothoid { k0: k, k1: 0.0 },
                    len: c.transition_m,
                    s0: s,
                    x0: st.0,
                    y0: st.1,
                    h0: st.2,
                };
                elements.push(e);
                s += e.len;
            }
            // 次の直線は理論上の ST から始める（数値積分の誤差を持ち越さない）
            cx = ips[i].x + c.tangent_len * bx;
            cy = ips[i].y + c.tangent_len * by;
        } else if defl[i].abs() > 170f64.to_radians() {
            // 折り返しエラー時も折れ線が消えないよう、当該 IP まで直線でつなぐ
            let (ax, ay, _) = dir(i - 1, i);
            let line_len = ((ips[i].x - cx) * ax + (ips[i].y - cy) * ay).max(0.0);
            push(
                &mut elements,
                &mut s,
                ElementKind::Line,
                line_len,
                cx,
                cy,
                ay.atan2(ax),
            );
            cx = ips[i].x;
            cy = ips[i].y;
        }
    }
    let (ax, ay, _) = dir(n - 2, n - 1);
    let last_len = ((ips[n - 1].x - cx) * ax + (ips[n - 1].y - cy) * ay).max(0.0);
    push(
        &mut elements,
        &mut s,
        ElementKind::Line,
        last_len,
        cx,
        cy,
        ay.atan2(ax),
    );

    Ok(Solved {
        enu,
        elements,
        curves,
        issues,
        total_len: s,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lip(x: f64, y: f64, mode: RadiusMode, r: Option<f64>, t: Transition) -> LocalIp {
        LocalIp {
            x,
            y,
            radius: r,
            mode,
            transition: t,
        }
    }
    fn origin() -> Enu {
        Enu::new(LonLat::new(139.7671, 35.6812))
    }
    fn spec() -> AlignSpec {
        AlignSpec::narrow_main()
    }
    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    /// 各曲線の終わり（数値積分で求めた位置）と、次の直線の始点（理論上の ST）の差の最大 [m]
    fn closure(s: &Solved) -> f64 {
        let mut worst: f64 = 0.0;
        for w in s.elements.windows(2) {
            let (x, y, h) = eval(&w[0], w[0].len);
            worst = worst.max((x - w[1].x0).hypot(y - w[1].y0));
            let dh = (h - w[1].h0).sin().abs();
            worst = worst.max(dh * 1000.0); // 向きのずれも 1km 先の位置のずれに換算して見る
        }
        worst
    }

    /// ゴールデン：単曲線（I = 90°、R = 500m、緩和曲線なし）。TL = R·tan(I/2) = 500、CL = R·I = 785.398
    #[test]
    fn golden_simple_curve() {
        let ips = [
            lip(0.0, 0.0, RadiusMode::Auto, None, Transition::None),
            lip(1000.0, 0.0, RadiusMode::Manual, Some(500.0), Transition::None),
            lip(1000.0, 1000.0, RadiusMode::Auto, None, Transition::None),
        ];
        let s = solve_planar(origin(), &ips, &spec()).unwrap_or_else(|e| panic!("{e}"));
        let c = s.curves[0];
        assert!(close(c.deflection, std::f64::consts::FRAC_PI_2, 1e-12));
        assert!(close(c.tangent_len, 500.0, 1e-9), "{}", c.tangent_len);
        assert!(close(c.arc_len, 785.398_163_397, 1e-6), "{}", c.arc_len);
        assert!(close(s.total_len, 500.0 + 785.398_163_397 + 500.0, 1e-6));
        let (x, y, _) = s.pose_at(s.total_len);
        assert!(
            close(x, 1000.0, 1e-6) && close(y, 1000.0, 1e-6),
            "終点が IP に一致: {x},{y}"
        );
        assert!(closure(&s) < 1e-6);
        assert!(s.is_valid());
    }

    /// ゴールデン：緩和曲線付き。値は細かい数値積分（Python、20万分割）で独立に求めたもの。
    #[test]
    fn golden_with_transitions() {
        for &(deg, r, l, tl_gold, cl_gold) in &[
            (90.0_f64, 500.0, 100.0, 550.816_374, 685.398_163),
            (30.0, 800.0, 80.0, 254.445_329, 338.879_020),
            (60.0, 400.0, 85.0, 273.858_461, 333.879_020),
        ] {
            let a = deg.to_radians();
            let ips = [
                lip(-2000.0, 0.0, RadiusMode::Auto, None, Transition::None),
                lip(0.0, 0.0, RadiusMode::Manual, Some(r), Transition::Fixed(l)),
                lip(
                    2000.0 * a.cos(),
                    2000.0 * a.sin(),
                    RadiusMode::Auto,
                    None,
                    Transition::None,
                ),
            ];
            let s = solve_planar(origin(), &ips, &spec()).unwrap_or_else(|e| panic!("{e}"));
            let c = s.curves[0];
            assert!(
                close(c.tangent_len, tl_gold, 1e-5),
                "{deg}°: TL {} vs {tl_gold}",
                c.tangent_len
            );
            assert!(
                close(c.arc_len, cl_gold, 1e-5),
                "{deg}°: CL {} vs {cl_gold}",
                c.arc_len
            );
            assert!(close(c.radius_m, r, 0.0));
            // 設計書の近似式とも 1cm 以内で一致する
            let approx = (r + l * l / (24.0 * r)) * (a / 2.0).tan() + l / 2.0 - l.powi(3) / (240.0 * r * r);
            assert!(close(c.tangent_len, approx, 0.01), "{deg}°: 近似 {approx}");
            assert!(closure(&s) < 0.001, "閉合誤差 {}", closure(&s));
            let (x, y, h) = s.pose_at(s.total_len);
            assert!(close(x, ips[2].x, 0.001) && close(y, ips[2].y, 0.001));
            assert!(close(h, a, 1e-9));
        }
    }

    #[test]
    fn right_turn_and_s_curve() {
        // 右曲がり → 左曲がり（反向曲線）
        let ips = [
            lip(0.0, 0.0, RadiusMode::Auto, None, Transition::Auto),
            lip(3000.0, 0.0, RadiusMode::Manual, Some(800.0), Transition::Auto),
            lip(6000.0, -2000.0, RadiusMode::Manual, Some(800.0), Transition::Auto),
            lip(9000.0, -2000.0, RadiusMode::Auto, None, Transition::Auto),
        ];
        let s = solve_planar(origin(), &ips, &spec()).unwrap_or_else(|e| panic!("{e}"));
        assert!(s.curves[0].deflection < 0.0 && s.curves[1].deflection > 0.0);
        assert!(s.curves[0].transition_m > 0.0);
        assert!(closure(&s) < 0.001);
        let (x, y, _) = s.pose_at(s.total_len);
        assert!(close(x, 9000.0, 0.001) && close(y, -2000.0, 0.001));
        // 距離が単調に増え、要素の長さの和が全長
        let sum: f64 = s.elements.iter().map(|e| e.len).sum();
        assert!(close(sum, s.total_len, 1e-6));
        assert!(s.elements.windows(2).all(|w| w[1].s0 > w[0].s0));
    }

    #[test]
    fn auto_radius_shrinks_to_fit_and_reports_overlap() {
        // IP 間 1000m、交角 60° が2つ続く：大きな半径では接線長が重なるので、自動で小さくなる
        let ips = [
            lip(0.0, 0.0, RadiusMode::Auto, None, Transition::Auto),
            lip(2000.0, 0.0, RadiusMode::Auto, None, Transition::Auto),
            lip(2500.0, 866.0, RadiusMode::Auto, None, Transition::Auto),
            lip(4500.0, 866.0, RadiusMode::Auto, None, Transition::Auto),
        ];
        let s = solve_planar(origin(), &ips, &spec()).unwrap_or_else(|e| panic!("{e}"));
        assert!(s.is_valid(), "{:?}", s.issues);
        let d12 = 500f64.hypot(866.0);
        assert!(s.curves[0].tangent_len + s.curves[1].tangent_len <= d12 + 1e-6);
        assert!(
            s.curves
                .iter()
                .all(|c| c.radius_m < 4000.0 && c.radius_m >= 400.0),
            "{:?}",
            s.curves
        );
        // 自動半径は候補の中で最大のもの（1段大きくすると重なる）
        let r0 = s.curves[0].radius_m;
        let bigger = spec()
            .preferred_radii
            .iter()
            .copied()
            .filter(|r| *r > r0)
            .fold(f64::INFINITY, f64::min);
        let l = spec().cant.transition_length(100.0, bigger);
        assert!(
            tangent_length(s.curves[0].deflection.abs(), bigger, l) + s.curves[1].tangent_len > d12 - 1e-6
        );

        // 手動で大きな半径を指定すると重なりのエラー
        let mut ips2 = ips;
        ips2[1] = lip(2000.0, 0.0, RadiusMode::Manual, Some(3000.0), Transition::Auto);
        let s2 = solve_planar(origin(), &ips2, &spec()).unwrap_or_else(|e| panic!("{e}"));
        assert!(!s2.is_valid());
        assert!(s2.issues.iter().any(|i| matches!(
            i,
            AlignIssue::TangentOverlap {
                from_ip: 1,
                to_ip: 2,
                ..
            }
        )));
    }

    #[test]
    fn issues_and_errors() {
        // 最小半径未満
        let ips = [
            lip(0.0, 0.0, RadiusMode::Auto, None, Transition::None),
            lip(1000.0, 0.0, RadiusMode::Manual, Some(300.0), Transition::None),
            lip(1000.0, 1000.0, RadiusMode::Auto, None, Transition::None),
        ];
        let s = solve_planar(origin(), &ips, &spec()).unwrap_or_else(|e| panic!("{e}"));
        assert!(s
            .issues
            .iter()
            .any(|i| matches!(i, AlignIssue::RadiusBelowMin { ip: 1, .. })));
        // 交角がごく小さいと緩和曲線を省く（警告）
        let ips = [
            lip(0.0, 0.0, RadiusMode::Auto, None, Transition::None),
            lip(
                1000.0,
                0.0,
                RadiusMode::Manual,
                Some(400.0),
                Transition::Fixed(80.0),
            ),
            lip(2000.0, 10.0, RadiusMode::Auto, None, Transition::None),
        ];
        let s = solve_planar(origin(), &ips, &spec()).unwrap_or_else(|e| panic!("{e}"));
        assert!(s
            .issues
            .iter()
            .any(|i| matches!(i, AlignIssue::TransitionDropped { ip: 1, .. })));
        assert!(s.is_valid());
        // 折り返し（エラーだが要素列・終点が破綻しない）
        let ips = [
            lip(0.0, 0.0, RadiusMode::Auto, None, Transition::None),
            lip(1000.0, 0.0, RadiusMode::Auto, None, Transition::None),
            lip(0.0, 10.0, RadiusMode::Auto, None, Transition::None),
        ];
        let s = solve_planar(origin(), &ips, &spec()).unwrap_or_else(|e| panic!("{e}"));
        assert!(s
            .issues
            .iter()
            .any(|i| matches!(i, AlignIssue::Reversal { ip: 1 })));
        assert!(s.total_len > 1900.0, "{}", s.total_len);
        let (rx, ry, _) = s.pose_at(s.total_len);
        assert!(close(rx, 0.0, 1e-6) && close(ry, 10.0, 1e-6), "{rx},{ry}");
        // 非有限の半径・緩和長でも NaN / inf に破綻しない
        let non_finite = [
            lip(0.0, 0.0, RadiusMode::Auto, None, Transition::None),
            lip(
                1000.0,
                0.0,
                RadiusMode::Manual,
                Some(f64::INFINITY),
                Transition::Fixed(f64::INFINITY),
            ),
            lip(1000.0, 1000.0, RadiusMode::Auto, None, Transition::None),
        ];
        let nf = solve_planar(origin(), &non_finite, &spec()).unwrap_or_else(|e| panic!("{e}"));
        assert!(nf.total_len.is_finite());
        assert!(nf.polyline(10.0).iter().all(LonLat::is_valid));
        // 入力の誤り
        assert_eq!(
            solve_planar(origin(), &ips[..1], &spec()).err(),
            Some(AlignError::TooFewPoints)
        );
        let dup = [ips[0], ips[0]];
        assert_eq!(
            solve_planar(origin(), &dup, &spec()).err(),
            Some(AlignError::DuplicatePoint(1))
        );
        assert!(AlignIssue::Reversal { ip: 1 }.message_ja().contains("IP1"));
    }

    #[test]
    fn straight_only() {
        let ips = [
            lip(0.0, 0.0, RadiusMode::Auto, None, Transition::Auto),
            lip(500.0, 500.0, RadiusMode::Auto, None, Transition::Auto),
        ];
        let s = solve_planar(origin(), &ips, &spec()).unwrap_or_else(|e| panic!("{e}"));
        assert!(s.curves.is_empty() && s.elements.len() == 1);
        assert!(close(s.total_len, 500f64.hypot(500.0), 1e-9));
    }
}

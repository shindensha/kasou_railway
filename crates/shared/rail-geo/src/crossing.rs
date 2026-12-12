//! 立体交差の判定（03章 §5、T-109）。
//!
//! 2本の線路の平面投影が交わる点を探し、交点での施工基面の差 `|z_a − z_b|` を必要離隔 `D` と比べる。
//! `D = 構造厚 + 建築限界の高さ`（既定：上の構造 1.5m ＋ 下の線路の建築限界 5.7m（電化）／4.5m（非電化））。
//! 足りなければエラー（同じ平面で交わるには、ダイヤモンドクロッシングのノードが要る）。
//! 相手の高さを動かせないときは、自分の施工基面をどこまで上げ下げすればよいかを示す。
//!
//! 候補の絞り込みは、線分ごとの外接矩形の重なりで行う（線路1本の点数は数千までなので十分速い）。
//!
//! trace: T-109

use serde::{Deserialize, Serialize};

/// 平面上の折れ線と、各点の距離（線形の始点から）。座標は共通の局所平面 [m]。
#[derive(Debug, Clone, PartialEq)]
pub struct Trace {
    pub pts: Vec<(f64, f64)>,
    pub s: Vec<f64>,
}

impl Trace {
    /// 点の列から距離を積み上げて作る。
    pub fn from_points(pts: Vec<(f64, f64)>) -> Self {
        let mut s = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if i > 0 {
                let q = pts[i - 1];
                acc += (p.0 - q.0).hypot(p.1 - q.1);
            }
            s.push(acc);
        }
        Self { pts, s }
    }

    fn bbox(&self, i: usize) -> (f64, f64, f64, f64) {
        let (a, b) = (self.pts[i], self.pts[i + 1]);
        (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
    }
}

/// 平面の交点。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PlanCrossing {
    pub s_a: f64,
    pub s_b: f64,
    pub x: f64,
    pub y: f64,
}

/// 2本の折れ線の交点。どちらかの端から `end_tol_m` 以内の交点（線路どうしが端でつながる所）は除く。
pub fn plan_crossings(a: &Trace, b: &Trace, end_tol_m: f64) -> Vec<PlanCrossing> {
    let mut out = Vec::new();
    if a.pts.len() < 2 || b.pts.len() < 2 {
        return out;
    }
    let (la, lb) = (a.s[a.s.len() - 1], b.s[b.s.len() - 1]);
    for i in 0..a.pts.len() - 1 {
        let ba = a.bbox(i);
        for j in 0..b.pts.len() - 1 {
            let bb = b.bbox(j);
            if ba.2 < bb.0 || bb.2 < ba.0 || ba.3 < bb.1 || bb.3 < ba.1 {
                continue;
            }
            let (p, p2, q, q2) = (a.pts[i], a.pts[i + 1], b.pts[j], b.pts[j + 1]);
            let r = (p2.0 - p.0, p2.1 - p.1);
            let sv = (q2.0 - q.0, q2.1 - q.1);
            let den = r.0 * sv.1 - r.1 * sv.0;
            if den.abs() < 1e-12 {
                continue; // 平行（重なりは別の検査で扱う）
            }
            let qp = (q.0 - p.0, q.1 - p.1);
            let t = (qp.0 * sv.1 - qp.1 * sv.0) / den;
            let u = (qp.0 * r.1 - qp.1 * r.0) / den;
            // 線分の境目での丸め誤差による見逃しを防ぎ、重複は後で除く
            const EPS: f64 = 1e-9;
            if !((-EPS..=1.0 + EPS).contains(&t) && (-EPS..=1.0 + EPS).contains(&u)) {
                continue;
            }
            let t = t.clamp(0.0, 1.0);
            let u = u.clamp(0.0, 1.0);
            let s_a = a.s[i] + t * (a.s[i + 1] - a.s[i]);
            let s_b = b.s[j] + u * (b.s[j + 1] - b.s[j]);
            let near_end = |s: f64, l: f64| s < end_tol_m || s > l - end_tol_m;
            if near_end(s_a, la) && near_end(s_b, lb) {
                continue;
            }
            out.push(PlanCrossing {
                s_a,
                s_b,
                x: p.0 + t * r.0,
                y: p.1 + t * r.1,
            });
        }
    }
    out.sort_by(|x, y| x.s_a.total_cmp(&y.s_a).then(x.s_b.total_cmp(&y.s_b)));
    let mut dedup: Vec<PlanCrossing> = Vec::with_capacity(out.len());
    for c in out {
        let dup = match dedup.last() {
            Some(p) => (p.s_a - c.s_a).abs() < 1e-3 && (p.s_b - c.s_b).abs() < 1e-3,
            None => false,
        };
        if !dup {
            dedup.push(c);
        }
    }
    dedup
}

/// 必要離隔の設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClearanceSpec {
    /// 上の構造物の厚さ [m]（高架橋の桁など）
    pub structure_m: f64,
    /// 下の線路の建築限界の高さ [m]：電化・非電化
    pub gauge_electrified_m: f64,
    pub gauge_non_electrified_m: f64,
}

impl Default for ClearanceSpec {
    fn default() -> Self {
        Self {
            structure_m: 1.5,
            gauge_electrified_m: 5.7,
            gauge_non_electrified_m: 4.5,
        }
    }
}

impl ClearanceSpec {
    /// 下の線路が電化かどうかで決まる必要離隔 [m]
    pub fn required(&self, lower_electrified: bool) -> f64 {
        self.structure_m
            + if lower_electrified {
                self.gauge_electrified_m
            } else {
                self.gauge_non_electrified_m
            }
    }
}

/// 交差の判定結果。`a` を自分（編集中の線路）、`b` を相手とする。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CrossingCheck {
    pub at: PlanCrossing,
    pub z_a: f64,
    pub z_b: f64,
    /// 施工基面の差 |z_a − z_b|
    pub dz: f64,
    pub required: f64,
    pub ok: bool,
    /// 自分が上か
    pub a_above: bool,
    /// 足りないとき、自分の施工基面をこの高さにすれば足りる（いまの上下関係のまま）
    pub fix_z_a: Option<f64>,
}

/// 交点ごとに離隔を調べる。`z_a`・`z_b` は距離から施工基面高を返す（縦断がなければ None で、その交点は飛ばす）。
pub fn check_crossings(
    a: &Trace,
    b: &Trace,
    z_a: impl Fn(f64) -> Option<f64>,
    z_b: impl Fn(f64) -> Option<f64>,
    a_electrified: bool,
    b_electrified: bool,
    spec: &ClearanceSpec,
) -> Vec<CrossingCheck> {
    plan_crossings(a, b, 1.0)
        .into_iter()
        .filter_map(|c| {
            let (za, zb) = (z_a(c.s_a)?, z_b(c.s_b)?);
            let a_above = za >= zb;
            // 下になる線路の建築限界で決まる
            let required = spec.required(if a_above { b_electrified } else { a_electrified });
            let dz = (za - zb).abs();
            let ok = dz >= required - 1e-9;
            let fix_z_a = (!ok).then_some(if a_above { zb + required } else { zb - required });
            Some(CrossingCheck {
                at: c,
                z_a: za,
                z_b: zb,
                dz,
                required,
                ok,
                a_above,
                fix_z_a,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(p: (f64, f64), q: (f64, f64)) -> Trace {
        let n = 20;
        Trace::from_points(
            (0..=n)
                .map(|i| {
                    let t = i as f64 / n as f64;
                    (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t)
                })
                .collect(),
        )
    }

    #[test]
    fn finds_plan_crossing() {
        let a = line((0.0, 0.0), (1000.0, 0.0));
        let b = line((300.0, -500.0), (300.0, 500.0));
        let c = plan_crossings(&a, &b, 1.0);
        assert_eq!(c.len(), 1);
        assert!((c[0].s_a - 300.0).abs() < 1e-9 && (c[0].s_b - 500.0).abs() < 1e-9);
        assert!((c[0].x - 300.0).abs() < 1e-9 && c[0].y.abs() < 1e-9);
        // 端でつながる線路（L 字）は交差とみなさない
        let l = line((1000.0, 0.0), (1000.0, 800.0));
        assert!(plan_crossings(&a, &l, 1.0).is_empty());
        // 平行・離れた線路
        assert!(plan_crossings(&a, &line((0.0, 10.0), (1000.0, 10.0)), 1.0).is_empty());
        // 交点が線分の境目でも1回だけ
        let d = line((500.0, -500.0), (500.0, 500.0));
        assert_eq!(plan_crossings(&a, &d, 1.0).len(), 1);
        // 斜め交差で線分の頂点ちょうどを通る場合も、丸め誤差で見逃さず1回だけ検出する
        let s1 = Trace::from_points(vec![(0.0, 0.0), (300.0, 100.0), (600.0, 200.0)]);
        let s2 = Trace::from_points(vec![(200.0, 300.0), (300.0, 100.0), (400.0, -100.0)]);
        let sc = plan_crossings(&s1, &s2, 1.0);
        assert_eq!(sc.len(), 1);
        assert!((sc[0].x - 300.0).abs() < 1e-6 && (sc[0].y - 100.0).abs() < 1e-6);
    }

    #[test]
    fn clearance() {
        let spec = ClearanceSpec::default();
        assert!((spec.required(true) - 7.2).abs() < 1e-9);
        assert!((spec.required(false) - 6.0).abs() < 1e-9);
        let a = line((0.0, 0.0), (1000.0, 0.0));
        let b = line((300.0, -500.0), (300.0, 500.0));
        // 自分は高さ 20m、相手は 14m（差 6m）：相手が電化なら 7.2m 要るので不足、非電化なら足りる
        let r = check_crossings(&a, &b, |_| Some(20.0), |_| Some(14.0), true, true, &spec);
        assert_eq!(r.len(), 1);
        assert!(!r[0].ok && r[0].a_above && (r[0].dz - 6.0).abs() < 1e-9);
        assert_eq!(r[0].fix_z_a, Some(21.2));
        let r = check_crossings(&a, &b, |_| Some(20.0), |_| Some(14.0), true, false, &spec);
        assert!(r[0].ok && r[0].fix_z_a.is_none());
        // 自分が下：自分の建築限界で決まり、下げる案になる
        let r = check_crossings(&a, &b, |_| Some(0.0), |_| Some(5.0), false, true, &spec);
        assert!(!r[0].ok && !r[0].a_above && (r[0].required - 6.0).abs() < 1e-9);
        assert_eq!(r[0].fix_z_a, Some(-1.0));
        // 縦断がない相手の交点は判定しない
        assert!(check_crossings(&a, &b, |_| Some(0.0), |_| None, true, true, &spec).is_empty());
    }
}

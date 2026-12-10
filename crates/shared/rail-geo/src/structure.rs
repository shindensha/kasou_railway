//! 構造物の自動判定と手動指定（03章 §4、T-108）。
//!
//! 施工基面高 `z_r` と地表 `z_g` の差 `h = z_r − z_g` で区分する。地表がない（水域）所は橋梁。
//! 最低区間長より短い区分は前後に吸収して細切れを作らない。地平と高架・地下の間は取付け区間（スロープ）。
//! 手動で指定した区間は自動判定で上書きしない。
//!
//! trace: T-108

use crate::vertical::VerticalProfile;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum StructureKind {
    /// 地平
    AtGrade,
    /// 盛土
    Embankment,
    /// 切土
    Cut,
    /// 高架橋
    Viaduct,
    /// トンネル
    Tunnel,
    /// 橋梁（水域）
    Bridge,
    /// 取付け区間（擁壁・U 型）
    Slope,
}

impl StructureKind {
    pub fn label_ja(self) -> &'static str {
        match self {
            StructureKind::AtGrade => "地平",
            StructureKind::Embankment => "盛土",
            StructureKind::Cut => "切土",
            StructureKind::Viaduct => "高架橋",
            StructureKind::Tunnel => "トンネル",
            StructureKind::Bridge => "橋梁",
            StructureKind::Slope => "取付け",
        }
    }
}

/// 構造物の区間 [from, to)。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StructureSpan {
    pub kind: StructureKind,
    pub from_m: f64,
    pub to_m: f64,
    /// 手動で指定した区間
    #[serde(default)]
    pub manual: bool,
}

impl StructureSpan {
    pub fn len(&self) -> f64 {
        self.to_m - self.from_m
    }
    pub fn is_empty(&self) -> bool {
        self.len() <= 0.0
    }
}

/// 判定の閾値（§4.1 の既定値・設定可）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructureSpec {
    /// これより深ければトンネル [m]
    pub tunnel_depth_m: f64,
    /// これより高ければ高架橋 [m]
    pub viaduct_height_m: f64,
    /// ±これ以内なら地平 [m]
    pub at_grade_tol_m: f64,
    /// トンネルとみなす最短の長さ [m]（短ければ切土）
    pub tunnel_min_len_m: f64,
    /// これより短い区分は前後に吸収する [m]
    pub min_run_m: f64,
}

impl Default for StructureSpec {
    fn default() -> Self {
        Self {
            tunnel_depth_m: 12.0,
            viaduct_height_m: 8.0,
            at_grade_tol_m: 0.5,
            tunnel_min_len_m: 50.0,
            min_run_m: 30.0,
        }
    }
}

fn kind_for(h: Option<f64>, spec: &StructureSpec) -> StructureKind {
    match h {
        None => StructureKind::Bridge,
        Some(h) if h <= -spec.tunnel_depth_m => StructureKind::Tunnel,
        Some(h) if h < -spec.at_grade_tol_m => StructureKind::Cut,
        Some(h) if h <= spec.at_grade_tol_m => StructureKind::AtGrade,
        Some(h) if h < spec.viaduct_height_m => StructureKind::Embankment,
        Some(_) => StructureKind::Viaduct,
    }
}

/// 縦断から構造物を自動で区分する（地表の測点の間ごとに、中点の高低差で決める）。
pub fn classify(p: &VerticalProfile, spec: &StructureSpec) -> Vec<StructureSpan> {
    let g = &p.ground;
    let mut runs: Vec<StructureSpan> = Vec::new();
    for w in g.windows(2) {
        let (a, b) = (w[0].s_m, w[1].s_m);
        if b <= a {
            continue;
        }
        let mid = (a + b) / 2.0;
        // 区間のどちらかの端が水域なら橋梁
        let h = match (w[0].z_m, w[1].z_m, p.z_at(mid)) {
            (Some(_), Some(_), Some(zr)) => p.ground_at(mid).map(|zg| zr - zg),
            _ => None,
        };
        push_run(&mut runs, kind_for(h, spec), a, b, false);
    }
    // 短いトンネルは切土
    for r in runs.iter_mut() {
        if r.kind == StructureKind::Tunnel && r.len() < spec.tunnel_min_len_m {
            r.kind = StructureKind::Cut;
        }
    }
    let mut runs = merge(runs);
    absorb_short(&mut runs, spec.min_run_m);
    mark_slopes(&mut runs);
    merge(runs)
}

fn push_run(runs: &mut Vec<StructureSpan>, kind: StructureKind, a: f64, b: f64, manual: bool) {
    match runs.last_mut() {
        Some(last) if last.kind == kind && last.manual == manual && (last.to_m - a).abs() < 1e-9 => {
            last.to_m = b
        }
        _ => runs.push(StructureSpan {
            kind,
            from_m: a,
            to_m: b,
            manual,
        }),
    }
}

fn merge(runs: Vec<StructureSpan>) -> Vec<StructureSpan> {
    let mut out: Vec<StructureSpan> = Vec::with_capacity(runs.len());
    for r in runs {
        if r.is_empty() {
            continue;
        }
        push_run(&mut out, r.kind, r.from_m, r.to_m, r.manual);
    }
    out
}

/// 最低区間長より短い区分を、長い方の隣（自動区間）に吸収する（橋梁・手動の区間は吸収しない）。
fn absorb_short(runs: &mut Vec<StructureSpan>, min_run: f64) {
    loop {
        let cand = runs
            .iter()
            .enumerate()
            .filter(|&(i, r)| {
                if !(r.len() < min_run && r.kind != StructureKind::Bridge && !r.manual) {
                    return false;
                }
                let p_auto = i > 0 && !runs[i - 1].manual;
                let n_auto = i + 1 < runs.len() && !runs[i + 1].manual;
                p_auto || n_auto
            })
            .min_by(|a, b| a.1.len().total_cmp(&b.1.len()))
            .map(|(i, _)| i);
        let Some(i) = cand else { return };
        let prev = if i > 0 && !runs[i - 1].manual {
            Some(runs[i - 1])
        } else {
            None
        };
        let next = if i + 1 < runs.len() && !runs[i + 1].manual {
            Some(runs[i + 1])
        } else {
            None
        };
        let into = match (prev, next) {
            (Some(p), Some(n)) => {
                if p.len() >= n.len() {
                    p.kind
                } else {
                    n.kind
                }
            }
            (Some(p), None) => p.kind,
            (None, Some(n)) => n.kind,
            (None, None) => return,
        };
        let before = runs.len();
        runs[i].kind = into;
        *runs = merge(std::mem::take(runs));
        if runs.len() >= before {
            return;
        }
    }
}

/// 地平（または盛土・切土）と高架・トンネルの間をつなぐ盛土・切土の区間を、取付け区間にする。
fn mark_slopes(runs: &mut [StructureSpan]) {
    use StructureKind::*;
    for i in 0..runs.len() {
        if runs[i].manual {
            continue;
        }
        let prev = i.checked_sub(1).map(|j| runs[j].kind);
        let next = runs.get(i + 1).map(|r| r.kind);
        let ramp = match runs[i].kind {
            Embankment => matches!((prev, next), (Some(Viaduct), _) | (_, Some(Viaduct))),
            Cut => matches!((prev, next), (Some(Tunnel), _) | (_, Some(Tunnel))),
            _ => false,
        };
        if ramp {
            runs[i].kind = Slope;
        }
    }
}

/// 自動判定の結果に手動の区間を重ねる（手動が優先。手動の区間は自動で上書きしない）。
pub fn apply_manual(auto: &[StructureSpan], manual: &[StructureSpan]) -> Vec<StructureSpan> {
    let mut man: Vec<StructureSpan> = manual
        .iter()
        .filter(|m| m.to_m > m.from_m)
        .map(|m| StructureSpan { manual: true, ..*m })
        .collect();
    man.sort_by(|a, b| a.from_m.total_cmp(&b.from_m));
    let mut out = Vec::new();
    for a in auto {
        // a から手動の区間を切り取った残り
        let mut pieces = vec![(a.from_m, a.to_m)];
        for m in &man {
            pieces = pieces
                .into_iter()
                .flat_map(|(f, t)| {
                    let mut v = Vec::new();
                    if m.from_m > f {
                        v.push((f, m.from_m.min(t)));
                    }
                    if m.to_m < t {
                        v.push((m.to_m.max(f), t));
                    }
                    v
                })
                .filter(|(f, t)| t > f)
                .collect();
        }
        out.extend(pieces.into_iter().map(|(f, t)| StructureSpan {
            kind: a.kind,
            from_m: f,
            to_m: t,
            manual: false,
        }));
    }
    out.extend(man);
    out.sort_by(|a, b| a.from_m.total_cmp(&b.from_m));
    merge(out)
}

/// 取付け区間の必要長 [m]：`L = Δz / i_max`（§4.3）。
pub fn ramp_length(dz_m: f64, max_grade: f64) -> f64 {
    if max_grade <= 0.0 {
        return f64::INFINITY;
    }
    dz_m.abs() / max_grade
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vertical::{GroundSample, VerticalIp};
    use StructureKind::*;

    fn flat_rail(len: f64, z: f64) -> Vec<VerticalIp> {
        vec![
            VerticalIp {
                s_m: 0.0,
                z_m: z,
                rv_m: None,
                locked: false,
            },
            VerticalIp {
                s_m: len,
                z_m: z,
                rv_m: None,
                locked: false,
            },
        ]
    }

    fn profile(ground: impl Fn(f64) -> Option<f64>, len: f64, rail_z: f64) -> VerticalProfile {
        let ground = (0..=(len / 10.0) as usize)
            .map(|i| GroundSample {
                s_m: i as f64 * 10.0,
                z_m: ground(i as f64 * 10.0),
            })
            .collect();
        VerticalProfile {
            ground,
            vips: flat_rail(len, rail_z),
        }
    }

    fn kinds(v: &[StructureSpan]) -> Vec<(StructureKind, f64, f64)> {
        v.iter().map(|r| (r.kind, r.from_m, r.to_m)).collect()
    }

    #[test]
    fn thresholds() {
        let s = StructureSpec::default();
        assert_eq!(kind_for(Some(-12.0), &s), Tunnel);
        assert_eq!(kind_for(Some(-11.9), &s), Cut);
        assert_eq!(kind_for(Some(-0.5), &s), AtGrade);
        assert_eq!(kind_for(Some(0.5), &s), AtGrade);
        assert_eq!(kind_for(Some(0.6), &s), Embankment);
        assert_eq!(kind_for(Some(8.0), &s), Viaduct);
        assert_eq!(kind_for(None, &s), Bridge);
    }

    #[test]
    fn classify_by_height() {
        // 線路は高さ 10m で水平。地表：10（地平）→ 5（盛土）→ 0（高架）→ 水域 → 30（トンネル）→ 15（切土）
        let p = profile(
            |s| match s as i64 {
                0..=300 => Some(10.0),
                301..=600 => Some(5.0),
                601..=900 => Some(0.0),
                901..=1000 => None,
                1001..=1500 => Some(30.0),
                _ => Some(15.0),
            },
            2000.0,
            10.0,
        );
        let r = classify(&p, &StructureSpec::default());
        let k: Vec<StructureKind> = r.iter().map(|x| x.kind).collect();
        // 盛土は高架の隣なので取付け区間になる。切土はトンネルの隣なので取付け区間
        assert_eq!(
            k,
            vec![AtGrade, Slope, Viaduct, Bridge, Tunnel, Slope],
            "{:?}",
            kinds(&r)
        );
        // 区間は切れ目なく全体を覆う
        assert_eq!(r[0].from_m, 0.0);
        assert_eq!(r.last().map(|x| x.to_m), Some(2000.0));
        for w in r.windows(2) {
            assert_eq!(w[0].to_m, w[1].from_m);
        }
    }

    #[test]
    fn short_runs_are_absorbed_but_bridges_kept() {
        // 地平の中に 20m の盛土（吸収される）と 20m の水路（橋梁として残る）
        let p = profile(
            |s| match s as i64 {
                500 => Some(8.0),
                800..=810 => None,
                _ => Some(10.0),
            },
            1500.0,
            10.0,
        );
        let r = classify(&p, &StructureSpec::default());
        let k: Vec<StructureKind> = r.iter().map(|x| x.kind).collect();
        assert_eq!(k, vec![AtGrade, Bridge, AtGrade], "{:?}", kinds(&r));
        // 短いトンネル（40m）は切土になる
        let p = profile(
            |s| {
                if (500.0..540.0).contains(&s) {
                    Some(30.0)
                } else {
                    Some(10.0)
                }
            },
            1500.0,
            10.0,
        );
        let r = classify(&p, &StructureSpec::default());
        assert!(!r.iter().any(|x| x.kind == Tunnel), "{:?}", kinds(&r));
    }

    #[test]
    fn manual_override_is_kept() {
        let auto = vec![
            StructureSpan {
                kind: AtGrade,
                from_m: 0.0,
                to_m: 1000.0,
                manual: false,
            },
            StructureSpan {
                kind: Embankment,
                from_m: 1000.0,
                to_m: 2000.0,
                manual: false,
            },
        ];
        let man = [StructureSpan {
            kind: Viaduct,
            from_m: 800.0,
            to_m: 1200.0,
            manual: true,
        }];
        let r = apply_manual(&auto, &man);
        assert_eq!(
            kinds(&r),
            vec![
                (AtGrade, 0.0, 800.0),
                (Viaduct, 800.0, 1200.0),
                (Embankment, 1200.0, 2000.0)
            ]
        );
        assert!(r[1].manual && !r[0].manual);
        // 保存して読み直しても手動の印が残る
        let j = serde_json::to_string(&r).unwrap_or_default();
        let back: Vec<StructureSpan> = serde_json::from_str(&j).unwrap_or_default();
        assert_eq!(back, r);
    }

    #[test]
    fn ramp() {
        // 地下 −15m から地平へ 25‰ で上げると 600m（§4.3 の例）
        assert!((ramp_length(-15.0, 0.025) - 600.0).abs() < 1e-9);
        assert!(ramp_length(1.0, 0.0).is_infinite());
    }

    #[test]
    fn absorb_short_stops_between_manual_spans() {
        let mut runs = vec![
            StructureSpan {
                kind: Viaduct,
                from_m: 0.0,
                to_m: 100.0,
                manual: true,
            },
            StructureSpan {
                kind: AtGrade,
                from_m: 100.0,
                to_m: 120.0,
                manual: false,
            },
            StructureSpan {
                kind: Tunnel,
                from_m: 120.0,
                to_m: 220.0,
                manual: true,
            },
        ];
        absorb_short(&mut runs, 60.0);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[1].kind, AtGrade);
    }
}

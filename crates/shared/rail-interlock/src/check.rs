//! 信号設備の検査（04章 §5.3）：
//! (a) すべての線路が軌道回路に属する（[`crate::TvdMap::check_cover`]）
//! (b) 同じ向きの主信号の間隔が、線路の最高速度での最小間隔を満たす。満たさなければ、その間隔で
//!     止まれる速度を提案する
//! (c) 分岐側の脚の継目が警標より外側にある
//!
//! ほかに、信号機の位置に継目がない（軌道回路の境界と信号がずれている）ものを知らせる。
//!
//! trace: T-207, T-208

use crate::aspect::{max_speed_for_spacing, required_spacing_m, BrakeSpec};
use crate::chain::Chain;
use crate::generate::fouling_m;
use crate::model::{Joint, Signal};
use crate::tvd::TvdMap;
use rail_track::{Dir, NodeId, NodeKind, SegmentId, TrackGraph};
use serde::Serialize;

/// 検査の入力。`joints`・`signals` は消した印を含んでよい（検査では見ない）。
pub struct CheckInput<'a> {
    pub graph: &'a TrackGraph,
    pub joints: &'a [Joint],
    pub signals: &'a [Signal],
    pub switch_number: &'a dyn Fn(NodeId) -> u8,
    pub line_speed_kmh: &'a dyn Fn(SegmentId) -> f64,
    pub downhill_permil: &'a dyn Fn(SegmentId, Dir, f64, f64) -> f64,
    pub brake: BrakeSpec,
}

/// 検査の結果。添字は入力の `joints`・`signals` の位置。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Issue {
    /// (a) 軌道回路の区切りの誤り
    Cover { message: String },
    /// (b) 信号間隔が短い
    Spacing {
        from: usize,
        to: usize,
        spacing_m: f64,
        need_m: f64,
        v_kmh: f64,
        /// この間隔で止まれる最高速度
        max_kmh: f64,
    },
    /// (c) 継目が警標の内側
    Fouling {
        joint: usize,
        node: NodeId,
        dist_m: f64,
        need_m: f64,
    },
    /// 信号機の位置に継目がない
    NoJoint { signal: usize },
}

impl Issue {
    /// 検査を通らない（エラー）か。継目のない信号は注意。
    pub fn is_error(&self) -> bool {
        !matches!(self, Issue::NoJoint { .. })
    }
}

/// 検査する。
pub fn check(inp: &CheckInput<'_>) -> Vec<Issue> {
    let g = inp.graph;
    let mut out = Vec::new();
    // (a)
    let live_joints: Vec<_> = inp
        .joints
        .iter()
        .filter(|j| j.origin.is_live())
        .map(|j| j.loc)
        .collect();
    if let Err(message) = TvdMap::build(g, live_joints.iter()).check_cover(g) {
        out.push(Issue::Cover { message });
    }
    // (c)
    for (i, j) in inp.joints.iter().enumerate() {
        if !j.origin.is_live() {
            continue;
        }
        let Some(seg) = g.segment(j.loc.seg) else { continue };
        for (n, dist) in [(seg.a, j.loc.at_m), (seg.b, seg.length_m - j.loc.at_m)] {
            // 線路の端ちょうどの継目は、その節点から切り離す（警標とは別の扱い）
            if dist < crate::tvd::END_EPS_M {
                continue;
            }
            if let Some(NodeKind::Switch(legs)) = g.node(n).map(|x| &x.kind) {
                if legs.toe == seg.id {
                    continue;
                }
                let need = fouling_m((inp.switch_number)(n));
                if dist < need - 1e-6 {
                    out.push(Issue::Fouling {
                        joint: i,
                        node: n,
                        dist_m: dist,
                        need_m: need,
                    });
                }
            }
        }
    }
    // (b)
    for c in Chain::all(g) {
        let v = c
            .steps
            .iter()
            .map(|t| (inp.line_speed_kmh)(t.seg))
            .fold(0.0, f64::max);
        for forward in [true, false] {
            let mut ps: Vec<(f64, usize)> = inp
                .signals
                .iter()
                .enumerate()
                .filter(|(_, s)| s.origin.is_live() && s.kind.is_main())
                .filter(|(_, s)| c.is_forward(s.loc.seg, s.dir) == Some(forward))
                .filter_map(|(i, s)| {
                    let p = c.pos_of(s.loc)?;
                    Some((if forward { p } else { c.length_m - p }, i))
                })
                .collect();
            ps.sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in ps.windows(2) {
                let (a, b) = (w[0], w[1]);
                let (xa, xb) = if forward {
                    (a.0, b.0)
                } else {
                    (c.length_m - b.0, c.length_m - a.0)
                };
                let down = c
                    .spans(xa, xb)
                    .into_iter()
                    .map(|(s, f, t)| {
                        let d = c
                            .steps
                            .iter()
                            .find(|x| x.seg == s)
                            .map(|x| if forward { x.dir } else { x.dir.reversed() })
                            .unwrap_or(Dir::AtoB);
                        (inp.downhill_permil)(s, d, f, t)
                    })
                    .fold(0.0, f64::max);
                let sys = inp.signals[a.1].aspects;
                let spacing = b.0 - a.0;
                let need = required_spacing_m(sys, v, down, &inp.brake);
                if spacing + 0.5 < need {
                    out.push(Issue::Spacing {
                        from: a.1,
                        to: b.1,
                        spacing_m: spacing,
                        need_m: need,
                        v_kmh: v,
                        max_kmh: max_speed_for_spacing(sys, spacing, down, &inp.brake),
                    });
                }
            }
        }
    }
    // 継目のない信号機
    for (i, s) in inp.signals.iter().enumerate() {
        if s.origin.is_live()
            && !live_joints
                .iter()
                .any(|j| j.seg == s.loc.seg && (j.at_m - s.loc.at_m).abs() <= 1.0)
        {
            out.push(Issue::NoJoint { signal: i });
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::aspect::AspectSystem;
    use crate::model::{Loc, Origin, SignalKind};
    use crate::tvd::tests::passing_loop;

    fn sig(seg: SegmentId, at_m: f64, dir: Dir) -> Signal {
        Signal {
            name: String::new(),
            loc: Loc { seg, at_m },
            dir,
            kind: SignalKind::Block,
            aspects: AspectSystem::Five,
            sight_m: None,
            origin: Origin::Pinned,
        }
    }

    fn joint(seg: SegmentId, at_m: f64) -> Joint {
        Joint {
            loc: Loc { seg, at_m },
            origin: Origin::Pinned,
        }
    }

    fn run(joints: &[Joint], signals: &[Signal], g: &TrackGraph) -> Vec<Issue> {
        check(&CheckInput {
            graph: g,
            joints,
            signals,
            switch_number: &|_| 10,
            line_speed_kmh: &|_| 100.0,
            downhill_permil: &|_, _, _, _| 0.0,
            brake: BrakeSpec::default(),
        })
    }

    #[test]
    fn detects_fouling_spacing_and_missing_joint() {
        let (g, [out_a, main, _, _], _) = passing_loop();
        // 分岐側の脚の 30 m（警標 52 m の内側）の継目、先端側の 2 m は問題なし、端ちょうどは切り離し
        let js = [
            joint(main, 30.0),
            joint(out_a, 1998.0),
            joint(main, 0.0),
            joint(main, 60.0),
        ];
        let issues = run(&js, &[], &g);
        let foul: Vec<_> = issues
            .iter()
            .filter_map(|i| match i {
                Issue::Fouling { joint, need_m, .. } => Some((*joint, *need_m)),
                _ => None,
            })
            .collect();
        assert_eq!(foul, vec![(0, fouling_m(10))]);
        // 同じ向きの閉塞信号が 200 m 間隔（100 km/h には 367 m 必要）→ 間隔の誤りと、止まれる速度の提案
        let ss = [
            sig(out_a, 500.0, Dir::AtoB),
            sig(out_a, 700.0, Dir::AtoB),
            sig(out_a, 1600.0, Dir::AtoB),
        ];
        let js2 = [joint(out_a, 500.0), joint(out_a, 700.0)];
        let issues = run(&js2, &ss, &g);
        let sp: Vec<_> = issues
            .iter()
            .filter_map(|i| match i {
                Issue::Spacing {
                    from, to, max_kmh, ..
                } => Some((*from, *to, *max_kmh)),
                _ => None,
            })
            .collect();
        assert_eq!(sp.len(), 1);
        assert_eq!((sp[0].0, sp[0].1), (0, 1));
        let s = BrakeSpec::default();
        assert!(required_spacing_m(AspectSystem::Five, sp[0].2, 0.0, &s) <= 200.0);
        assert!(sp[0].2 > 0.0);
        // 継目のない 1600 m の信号は注意（エラーではない）
        let nj: Vec<_> = issues
            .iter()
            .filter(|i| matches!(i, Issue::NoJoint { .. }))
            .collect();
        assert_eq!(nj.len(), 1);
        assert!(!nj[0].is_error());
        // 逆向きの信号は別に数える（間隔の誤りにならない）
        let ss2 = [sig(out_a, 500.0, Dir::AtoB), sig(out_a, 700.0, Dir::BtoA)];
        assert!(!run(&js2, &ss2, &g)
            .iter()
            .any(|i| matches!(i, Issue::Spacing { .. })));
        // 消した印は見ない
        let mut gone = ss.clone();
        gone[1].origin = Origin::Removed;
        assert!(!run(&js2, &gone, &g)
            .iter()
            .any(|i| matches!(i, Issue::Spacing { .. })));
    }
}

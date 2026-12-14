//! 軌道回路の継目と信号機の自動配置（04章 §5.1・5.2、SIG-001・SIG-002、T-207・T-208）。
//!
//! 1. 継目：分岐器の先端側は先端から 5 m、分岐側の脚は警標（分岐器の前端からリード長＋線間が
//!    3 m に開くまで）の 3 m 先。脚が短く両端の継目が入らなければ置かない（2つの分岐器が1つの軌道回路）
//! 2. 出発信号：駅の番線（両端が分岐器か車止めで 80 m 以上の線路）の分岐器側の継目に、分岐器へ向けて
//! 3. 場内信号：駅エリアの境界から内へ入って最初の分岐器の、120 m（過走余裕 100 m ＋余裕）手前に、駅へ向けて
//! 4. 閉塞信号：駅の外が半分以上の一続きの線路で、同じ向きの信号の間を、最小間隔（[`crate::aspect::required_spacing_m`]）
//!    以上の等間隔に分ける（両方向。複線の片方向化は閉塞方式 T-211 で区間ごとに決める）
//! 5. 置いた信号の位置にも継目を置く
//!
//! 手動の要素（[`Origin::Pinned`]）と消した印（[`Origin::Removed`]）の近くには置かない。
//!
//! trace: T-207, T-208

use crate::aspect::{required_spacing_m, AspectSystem, BrakeSpec};
use crate::chain::{plain_next, Chain};
use crate::model::{Joint, Loc, Origin, Signal, SignalKind};
use rail_track::{Dir, NodeId, NodeKind, SegmentId, TrackClass, TrackGraph, Travel};
use std::collections::BTreeMap;

/// 先端側の継目の、分岐器の前端からの距離 [m]
pub const TOE_JOINT_M: f64 = 5.0;
/// 警標の先の余裕 [m]
pub const JOINT_MARGIN_M: f64 = 3.0;
/// 平面交差の脚の継目の距離 [m]
pub const CROSSING_JOINT_M: f64 = 10.0;
/// 両端の継目の間に残す最小の長さ [m]
pub const MIN_GAP_M: f64 = 5.0;
/// 出発信号を置く番線の最小の長さ [m]
pub const MIN_STATION_TRACK_M: f64 = 80.0;
/// 場内信号の、最も外側の分岐器からの距離 [m]（過走余裕 100 m ＋ 余裕 20 m）
pub const HOME_BEFORE_SWITCH_M: f64 = 120.0;
/// 警標での線間 [m]
pub const FOUL_SPACING_M: f64 = 3.0;

/// 警標の、分岐器の前端からの距離 [m]：リード長（2.2·N）＋線間が 3 m に開くまで（3·N）。
pub fn fouling_m(number: u8) -> f64 {
    let n = f64::from(number.max(1));
    2.2 * n + FOUL_SPACING_M * n
}

/// 生成の入力。
pub struct GenInput<'a> {
    pub graph: &'a TrackGraph,
    /// 線路の属する駅（駅の外の線路は入れない）
    pub station_of: &'a BTreeMap<SegmentId, i64>,
    pub switch_number: &'a dyn Fn(NodeId) -> u8,
    pub line_speed_kmh: &'a dyn Fn(SegmentId) -> f64,
    /// 線路を `dir` の向きに [from, to]（a 端からの距離）進むときの最も急な下り勾配 [‰]
    pub downhill_permil: &'a dyn Fn(SegmentId, Dir, f64, f64) -> f64,
    pub system: AspectSystem,
    pub brake: BrakeSpec,
    /// 残す継目（手動・消した印）
    pub keep_joints: &'a [Joint],
    /// 残す信号機（手動・消した印）
    pub keep_signals: &'a [Signal],
}

/// 生成した信号機。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NewSignal {
    pub loc: Loc,
    pub dir: Dir,
    pub kind: SignalKind,
    /// 場内信号の駅
    pub station: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Generated {
    pub joints: Vec<Loc>,
    pub signals: Vec<NewSignal>,
}

/// 線路 `s` の端の節点 `n` の側に置く継目の、`n` からの距離（分岐器・平面交差でなければ None）。
pub fn leg_joint_m(g: &TrackGraph, n: NodeId, s: SegmentId, number: &dyn Fn(NodeId) -> u8) -> Option<f64> {
    match &g.node(n)?.kind {
        NodeKind::Switch(legs) if legs.toe == s => Some(TOE_JOINT_M),
        NodeKind::Switch(_) => Some(fouling_m(number(n)) + JOINT_MARGIN_M),
        NodeKind::Crossing(_) => Some(CROSSING_JOINT_M),
        _ => None,
    }
}

/// 線路 `s` に置く分岐器まわりの継目（a 端側、b 端側）。入らなければ None。
pub fn switch_joints(
    g: &TrackGraph,
    s: SegmentId,
    number: &dyn Fn(NodeId) -> u8,
) -> (Option<f64>, Option<f64>) {
    let Some(seg) = g.segment(s) else {
        return (None, None);
    };
    let l = seg.length_m;
    let da = leg_joint_m(g, seg.a, s, number);
    let db = leg_joint_m(g, seg.b, s, number);
    match (da, db) {
        (Some(a), Some(b)) if a + b + MIN_GAP_M <= l => (Some(a), Some(l - b)),
        (Some(_), Some(_)) => (None, None),
        (Some(a), None) if a + MIN_GAP_M <= l => (Some(a), None),
        (None, Some(b)) if b + MIN_GAP_M <= l => (None, Some(l - b)),
        _ => (None, None),
    }
}

fn near(a: Loc, b: Loc, d: f64) -> bool {
    a.seg == b.seg && (a.at_m - b.at_m).abs() <= d
}

/// 進む向きに `x` m 進んだ位置（travel の始まりから）。
fn loc_in(g: &TrackGraph, t: Travel, x: f64) -> Option<Loc> {
    let l = g.segment(t.seg)?.length_m;
    let x = x.clamp(0.0, l);
    Some(Loc {
        seg: t.seg,
        at_m: match t.dir {
            Dir::AtoB => x,
            Dir::BtoA => l - x,
        },
    })
}

struct Builder<'a, 'b> {
    inp: &'b GenInput<'a>,
    out: Generated,
}

impl Builder<'_, '_> {
    fn add_joint(&mut self, loc: Loc) {
        let taken = self
            .inp
            .keep_joints
            .iter()
            .map(|j| j.loc)
            .chain(self.out.joints.iter().copied())
            .any(|j| near(j, loc, 1.0));
        if !taken {
            self.out.joints.push(loc);
        }
    }

    /// 信号機を足す（同じ向きの信号が近くにあれば足さない）。足したら true。
    fn add_signal(&mut self, s: NewSignal, keep_m: f64) -> bool {
        let taken_keep = self
            .inp
            .keep_signals
            .iter()
            .any(|k| k.dir == s.dir && near(k.loc, s.loc, keep_m));
        let taken_new = self
            .out
            .signals
            .iter()
            .any(|k| k.dir == s.dir && near(k.loc, s.loc, 5.0));
        if taken_keep || taken_new {
            return false;
        }
        self.out.signals.push(s);
        true
    }
}

/// 継目と信号機を生成する（残す要素は含めない）。
pub fn generate(inp: &GenInput<'_>) -> Generated {
    let g = inp.graph;
    let mut b = Builder {
        inp,
        out: Generated::default(),
    };
    // 1. 分岐器まわりの継目
    for s in g.segments() {
        let (ja, jb) = switch_joints(g, s.id, inp.switch_number);
        for x in [ja, jb].into_iter().flatten() {
            b.add_joint(Loc { seg: s.id, at_m: x });
        }
    }
    // 2. 出発信号
    for s in g.segments() {
        if !inp.station_of.contains_key(&s.id) || s.length_m < MIN_STATION_TRACK_M {
            continue;
        }
        let kind_at = |n: NodeId| g.node(n).map(|x| &x.kind);
        let closed = |n: NodeId| {
            matches!(
                kind_at(n),
                Some(NodeKind::Switch(_) | NodeKind::Crossing(_) | NodeKind::BufferStop)
            )
        };
        if !(closed(s.a) && closed(s.b)) {
            continue;
        }
        let kind = match s.attrs.track_class {
            TrackClass::Siding | TrackClass::Depot => SignalKind::Shunt,
            _ => SignalKind::Starting,
        };
        let (ja, jb) = switch_joints(g, s.id, inp.switch_number);
        if let (Some(x), Some(NodeKind::Switch(_))) = (ja, kind_at(s.a)) {
            let loc = Loc { seg: s.id, at_m: x };
            b.add_signal(
                NewSignal {
                    loc,
                    dir: Dir::BtoA,
                    kind,
                    station: None,
                },
                5.0,
            );
        }
        if let (Some(x), Some(NodeKind::Switch(_))) = (jb, kind_at(s.b)) {
            let loc = Loc { seg: s.id, at_m: x };
            b.add_signal(
                NewSignal {
                    loc,
                    dir: Dir::AtoB,
                    kind,
                    station: None,
                },
                5.0,
            );
        }
    }
    // 3. 場内信号
    let limit = g.segments().count() + 1;
    for n in g.nodes() {
        if !matches!(n.kind, NodeKind::Plain) {
            continue;
        }
        let segs = g.segments_at(n.id);
        let [x, y] = segs.as_slice() else { continue };
        for (inner, outer) in [(*x, *y), (*y, *x)] {
            let Some(&st) = inp.station_of.get(&inner) else {
                continue;
            };
            if inp.station_of.get(&outer) == Some(&st) {
                continue;
            }
            // 駅へ入る向きにたどって最初の分岐器
            let Some(dir) = g.segment(inner).and_then(|s| s.dir_from(n.id)) else {
                continue;
            };
            let mut inward = vec![Travel { seg: inner, dir }];
            for _ in 0..limit {
                let Some(last) = inward.last().copied() else { break };
                match plain_next(g, last) {
                    Some(nx) if !inward.iter().any(|t| t.seg == nx.seg) => inward.push(nx),
                    _ => break,
                }
            }
            let Some(last) = inward.last().copied() else {
                continue;
            };
            let end = g.segment(last.seg).map(|s| s.exit(last.dir));
            if !matches!(
                end.and_then(|e| g.node(e)).map(|x| &x.kind),
                Some(NodeKind::Switch(_) | NodeKind::Crossing(_))
            ) {
                continue;
            }
            // 分岐器から逆向き（駅の外へ）にたどる並び
            let mut back: Vec<Travel> = inward
                .iter()
                .rev()
                .map(|t| Travel {
                    seg: t.seg,
                    dir: t.dir.reversed(),
                })
                .collect();
            if let Some(od) = g.segment(outer).and_then(|s| s.dir_from(n.id)) {
                back.push(Travel { seg: outer, dir: od });
                for _ in 0..limit {
                    let Some(l) = back.last().copied() else { break };
                    match plain_next(g, l) {
                        Some(nx) if !back.iter().any(|t| t.seg == nx.seg) => back.push(nx),
                        _ => break,
                    }
                }
            }
            let total: f64 = back
                .iter()
                .filter_map(|t| g.segment(t.seg))
                .map(|s| s.length_m)
                .sum();
            let want = if total >= HOME_BEFORE_SWITCH_M + 10.0 {
                HOME_BEFORE_SWITCH_M
            } else if total >= 30.0 {
                total - 10.0
            } else {
                continue;
            };
            let mut acc = 0.0;
            for t in &back {
                let l = g.segment(t.seg).map(|s| s.length_m).unwrap_or(0.0);
                if acc + l >= want {
                    if let Some(loc) = loc_in(g, *t, want - acc) {
                        b.add_signal(
                            NewSignal {
                                loc,
                                dir: t.dir.reversed(),
                                kind: SignalKind::Home,
                                station: Some(st),
                            },
                            20.0,
                        );
                    }
                    break;
                }
                acc += l;
            }
        }
    }
    // 4. 閉塞信号
    for c in Chain::all(g) {
        if c.length_m <= 0.0 {
            continue;
        }
        let outside: f64 = c
            .steps
            .iter()
            .zip(&c.lens)
            .filter(|(t, _)| !inp.station_of.contains_key(&t.seg))
            .map(|(_, l)| *l)
            .sum();
        if outside < c.length_m * 0.5 {
            continue;
        }
        let v = c
            .steps
            .iter()
            .map(|t| (inp.line_speed_kmh)(t.seg))
            .fold(0.0, f64::max);
        for forward in [true, false] {
            // この向きの主信号の位置（この向きの始まりからの距離）
            let mut pts: Vec<f64> = inp
                .keep_signals
                .iter()
                .filter(|s| s.origin == Origin::Pinned && s.kind.is_main())
                .map(|s| (s.loc, s.dir))
                .chain(
                    b.out
                        .signals
                        .iter()
                        .filter(|s| s.kind.is_main())
                        .map(|s| (s.loc, s.dir)),
                )
                .filter(|(l, d)| c.is_forward(l.seg, *d) == Some(forward))
                .filter_map(|(l, _)| c.pos_of(l))
                .map(|p| if forward { p } else { c.length_m - p })
                .collect();
            pts.push(0.0);
            pts.push(c.length_m);
            pts.sort_by(f64::total_cmp);
            pts.dedup_by(|a, b| (*a - *b).abs() < 1.0);
            // この向きの最も急な下り勾配（並び全体）
            let down = c
                .steps
                .iter()
                .map(|t| {
                    let l = g.segment(t.seg).map(|s| s.length_m).unwrap_or(0.0);
                    let d = if forward { t.dir } else { t.dir.reversed() };
                    (inp.downhill_permil)(t.seg, d, 0.0, l)
                })
                .fold(0.0, f64::max);
            let need = required_spacing_m(inp.system, v, down, &inp.brake);
            for w in pts.windows(2) {
                let span = w[1] - w[0];
                let n = (span / need).floor() as usize;
                if n < 2 {
                    continue;
                }
                let step = span / n as f64;
                for k in 1..n {
                    let x = w[0] + step * k as f64;
                    let xf = if forward { x } else { c.length_m - x };
                    if let Some((loc, dir)) = c.loc_at(xf, forward) {
                        b.add_signal(
                            NewSignal {
                                loc,
                                dir,
                                kind: SignalKind::Block,
                                station: None,
                            },
                            20.0,
                        );
                    }
                }
            }
        }
    }
    // 5. 信号機の位置の継目
    let locs: Vec<Loc> = b.out.signals.iter().map(|s| s.loc).collect();
    for l in locs {
        b.add_joint(l);
    }
    b.out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::tvd::TvdMap;
    use rail_core::geo::LonLat;
    use rail_track::SwitchLegs;

    /// 単線の駅間：駅 A（行違い）─ 6 km ─ 駅 B（行違い）。駅の外は普通の接続点で分かれている。
    fn two_stations() -> (TrackGraph, BTreeMap<SegmentId, i64>) {
        let mut g = TrackGraph::new();
        let p = LonLat::new(0.0, 0.0);
        let mut station_of = BTreeMap::new();
        let mut node = |k| g.add_node(p, k);
        let e0 = node(NodeKind::BufferStop);
        let ba0 = node(NodeKind::Plain);
        let a1 = node(NodeKind::Plain);
        let a2 = node(NodeKind::Plain);
        let ba1 = node(NodeKind::Plain);
        let bb0 = node(NodeKind::Plain);
        let b1 = node(NodeKind::Plain);
        let b2 = node(NodeKind::Plain);
        let bb1 = node(NodeKind::Plain);
        let e1 = node(NodeKind::BufferStop);
        let mut seg = |a, b, l| g.add_segment(a, b, l).unwrap();
        let out0 = seg(e0, ba0, 1500.0);
        let ain0 = seg(ba0, a1, 300.0);
        let amain = seg(a1, a2, 600.0);
        let aside = seg(a1, a2, 610.0);
        let ain1 = seg(a2, ba1, 300.0);
        let mid = seg(ba1, bb0, 6000.0);
        let bin0 = seg(bb0, b1, 300.0);
        let bmain = seg(b1, b2, 600.0);
        let bside = seg(b1, b2, 610.0);
        let bin1 = seg(b2, bb1, 300.0);
        let out1 = seg(bb1, e1, 1500.0);
        let _ = (out0, out1, mid);
        for (sw, toe, m, s) in [
            (a1, ain0, amain, aside),
            (a2, ain1, amain, aside),
            (b1, bin0, bmain, bside),
            (b2, bin1, bmain, bside),
        ] {
            g.set_kind(
                sw,
                NodeKind::Switch(SwitchLegs {
                    toe,
                    branches: vec![m, s],
                }),
            )
            .unwrap();
        }
        for s in [ain0, amain, aside, ain1] {
            station_of.insert(s, 1);
        }
        for s in [bin0, bmain, bside, bin1] {
            station_of.insert(s, 2);
        }
        (g, station_of)
    }

    fn run(g: &TrackGraph, st: &BTreeMap<SegmentId, i64>, keep_j: &[Joint], keep_s: &[Signal]) -> Generated {
        generate(&GenInput {
            graph: g,
            station_of: st,
            switch_number: &|_| 10,
            line_speed_kmh: &|_| 100.0,
            downhill_permil: &|_, _, _, _| 0.0,
            system: AspectSystem::Five,
            brake: BrakeSpec::default(),
            keep_joints: keep_j,
            keep_signals: keep_s,
        })
    }

    #[test]
    fn generates_station_and_block_signals() {
        let (g, st) = two_stations();
        let out = run(&g, &st, &[], &[]);
        let count = |k: SignalKind| out.signals.iter().filter(|s| s.kind == k).count();
        // 各駅：場内 2、出発 4（本線・副本線の両端）
        assert_eq!(count(SignalKind::Home), 4);
        assert_eq!(count(SignalKind::Starting), 8);
        // 場内信号は最も外側の分岐器の 120 m 手前（駅の内側の 300 m の線路の上）、駅へ向けて
        for h in out.signals.iter().filter(|s| s.kind == SignalKind::Home) {
            let seg = g.segment(h.loc.seg).unwrap();
            let toward = seg.exit(h.dir);
            let d = match h.dir {
                Dir::AtoB => seg.length_m - h.loc.at_m,
                Dir::BtoA => h.loc.at_m,
            };
            assert!(matches!(g.node(toward).unwrap().kind, NodeKind::Switch(_)));
            assert!((d - HOME_BEFORE_SWITCH_M).abs() < 1e-9);
        }
        // 出発信号は警標の先（分岐側の脚：10番で 52 m ＋ 3 m）
        for s in out.signals.iter().filter(|s| s.kind == SignalKind::Starting) {
            let seg = g.segment(s.loc.seg).unwrap();
            let d = match s.dir {
                Dir::AtoB => seg.length_m - s.loc.at_m,
                Dir::BtoA => s.loc.at_m,
            };
            assert!((d - (fouling_m(10) + JOINT_MARGIN_M)).abs() < 1e-9);
        }
        // 駅間（場内から場内まで約 6.6 km）に両方向の閉塞信号。間隔はすべて最小間隔以上
        let need = required_spacing_m(AspectSystem::Five, 100.0, 0.0, &BrakeSpec::default());
        assert!(count(SignalKind::Block) >= 2 * ((6600.0 / need).floor() as usize - 1) - 2);
        let chains = Chain::all(&g);
        for c in chains.iter().filter(|c| c.length_m > 5000.0) {
            for forward in [true, false] {
                let mut ps: Vec<f64> = out
                    .signals
                    .iter()
                    .filter(|s| c.is_forward(s.loc.seg, s.dir) == Some(forward))
                    .filter_map(|s| c.pos_of(s.loc))
                    .collect();
                ps.sort_by(f64::total_cmp);
                assert!(ps.len() >= 5);
                for w in ps.windows(2) {
                    assert!(w[1] - w[0] >= need - 1e-6, "{} < {need}", w[1] - w[0]);
                }
            }
        }
        // 継目は信号機の位置すべてにある。軌道回路は漏れなく区切られる
        for s in &out.signals {
            assert!(out.joints.iter().any(|j| near(*j, s.loc, 1e-6)));
        }
        let m = TvdMap::build(&g, out.joints.iter());
        assert!(m.check_cover(&g).is_ok());
        // 駅の4つの分岐器はそれぞれ別の軌道回路
        let sw: Vec<usize> = g
            .nodes()
            .filter(|n| matches!(n.kind, NodeKind::Switch(_)))
            .filter_map(|n| m.of_node(n.id))
            .collect();
        assert_eq!(sw.len(), 4);
        let mut u = sw.clone();
        u.sort_unstable();
        u.dedup();
        assert_eq!(u.len(), 4);
    }

    #[test]
    fn steeper_and_faster_means_fewer_signals() {
        let (g, st) = two_stations();
        let base = run(&g, &st, &[], &[]);
        let fast = generate(&GenInput {
            graph: &g,
            station_of: &st,
            switch_number: &|_| 10,
            line_speed_kmh: &|_| 130.0,
            downhill_permil: &|_, _, _, _| 25.0,
            system: AspectSystem::Five,
            brake: BrakeSpec::default(),
            keep_joints: &[],
            keep_signals: &[],
        });
        let blocks = |o: &Generated| o.signals.iter().filter(|s| s.kind == SignalKind::Block).count();
        assert!(blocks(&fast) < blocks(&base));
    }

    #[test]
    fn pinned_and_removed_are_respected() {
        let (g, st) = two_stations();
        let first = run(&g, &st, &[], &[]);
        let home = first
            .signals
            .iter()
            .find(|s| s.kind == SignalKind::Home)
            .copied()
            .unwrap();
        let joint = first.joints[0];
        // 場内信号を消した印、継目を消した印 → 同じ所には置かない
        let removed_s = Signal {
            name: String::new(),
            loc: home.loc,
            dir: home.dir,
            kind: home.kind,
            aspects: AspectSystem::Five,
            sight_m: None,
            origin: Origin::Removed,
        };
        let removed_j = Joint {
            loc: joint,
            origin: Origin::Removed,
        };
        let again = run(&g, &st, &[removed_j], std::slice::from_ref(&removed_s));
        assert!(!again
            .signals
            .iter()
            .any(|s| s.dir == home.dir && near(s.loc, home.loc, 1.0)));
        assert!(!again.joints.iter().any(|j| near(*j, joint, 0.5)));
        assert_eq!(again.signals.len(), first.signals.len() - 1);
        // 手動の閉塞信号は、その前後の分け方の基準になる（手動の近くに自動は置かない）
        let blk = first
            .signals
            .iter()
            .find(|s| s.kind == SignalKind::Block)
            .copied()
            .unwrap();
        let pinned = Signal {
            loc: Loc {
                seg: blk.loc.seg,
                at_m: blk.loc.at_m + 7.0,
            },
            origin: Origin::Pinned,
            kind: SignalKind::Block,
            dir: blk.dir,
            ..removed_s
        };
        let third = run(&g, &st, &[], std::slice::from_ref(&pinned));
        assert!(!third
            .signals
            .iter()
            .any(|s| s.dir == blk.dir && near(s.loc, pinned.loc, 20.0)));
    }

    #[test]
    fn short_crossover_is_one_tvd() {
        // 2本の並行線を 40 m の渡り線でつなぐ：渡り線には継目が入らず、2つの分岐器が1つの軌道回路
        let mut g = TrackGraph::new();
        let p = LonLat::new(0.0, 0.0);
        let a0 = g.add_node(p, NodeKind::BufferStop);
        let a1 = g.add_node(p, NodeKind::Plain);
        let a2 = g.add_node(p, NodeKind::BufferStop);
        let b0 = g.add_node(p, NodeKind::BufferStop);
        let b1 = g.add_node(p, NodeKind::Plain);
        let b2 = g.add_node(p, NodeKind::BufferStop);
        let ta = g.add_segment(a0, a1, 500.0).unwrap();
        let ta2 = g.add_segment(a1, a2, 500.0).unwrap();
        let tb = g.add_segment(b0, b1, 500.0).unwrap();
        let tb2 = g.add_segment(b1, b2, 500.0).unwrap();
        let x = g.add_segment(a1, b1, 40.0).unwrap();
        g.set_kind(
            a1,
            NodeKind::Switch(SwitchLegs {
                toe: ta,
                branches: vec![ta2, x],
            }),
        )
        .unwrap();
        g.set_kind(
            b1,
            NodeKind::Switch(SwitchLegs {
                toe: tb2,
                branches: vec![tb, x],
            }),
        )
        .unwrap();
        assert_eq!(switch_joints(&g, x, &|_| 10), (None, None));
        let st = BTreeMap::new();
        let out = run(&g, &st, &[], &[]);
        let m = TvdMap::build(&g, out.joints.iter());
        assert!(m.check_cover(&g).is_ok());
        assert_eq!(m.of_node(a1), m.of_node(b1));
    }
}

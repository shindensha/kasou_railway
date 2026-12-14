//! 配線能力の自動判定（04章 §3、STN-007・STN-008、T-206）。
//!
//! 駅の線路（線路網の部分グラフ）を、分岐器の向き（先端 ↔ 定位・反位）に従ってたどって判定する。
//! 駅の外へつながる所が「境界」で、駅の軸に沿って A 側・B 側に分ける。
//!
//! - 交換（単線、A・B 側の入口がそれぞれ1つ）：A 側から入った列車と B 側から入った列車が、
//!   別々の番線（有効長 ≥ 列車長）に止まり、相手の番線を通らずに反対側へ出られる
//! - 同時進入：両方の進入の経路が重ならず、止まった番線の先（過走の先の分岐器）が相手の経路に
//!   かからない（安全側線＝車止めで終わる短い線路へ分かれる分岐器なら可）
//! - 1線スルー：分岐器の定位（直線）だけで A 側から B 側へ抜けられる
//! - 追越し（向きごと）：待避する番線に止まった列車を、別の線路で通過できる。通過側の制限速度
//!   （反位を通る分岐器の制限の最小、すべて定位なら制限なし）
//! - 折返し（側ごと）：止まって向きを変え、元の側へ出られる。本線をふさがない（反対側へ抜ける経路を
//!   すべてふさぐ番線は使わない）こと。複線（入口が2つ以上）では、入ってきた線路と別の線路で出る
//!
//! trace: T-206

use rail_track::{Dir, NodeId, NodeKind, SegmentId, TrackGraph, Travel};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// 境界の側（駅の軸の小さい側が A、大きい側が B）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum End {
    A,
    B,
}

impl End {
    pub fn other(self) -> End {
        match self {
            End::A => End::B,
            End::B => End::A,
        }
    }
}

/// 判定の入力。
pub struct CapInput<'a> {
    pub graph: &'a TrackGraph,
    /// 駅の線路
    pub inside: &'a BTreeSet<SegmentId>,
    /// 線路ごとの有効長 [m]（ホームの有効長、なければ既定値）
    pub effective: &'a BTreeMap<SegmentId, f64>,
    /// 境界の節点がどちらの側か
    pub side_of: &'a dyn Fn(NodeId) -> End,
    /// 分岐側の制限速度 [km/h]
    pub switch_speed: &'a dyn Fn(NodeId) -> f64,
}

/// 交換の判定。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CrossCap {
    pub possible: bool,
    /// 同時進入できる組がある
    pub simultaneous: bool,
    /// 1線スルー（定位だけで通り抜けられる）
    pub through_track: bool,
    /// 行き違える番線の組（A 側の列車, B 側の列車）
    pub pairs: Vec<(i64, i64)>,
}

/// 追越しの判定（最良の組）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OvertakeCap {
    /// 待避する番線
    pub wait: i64,
    /// 通過側の制限速度 [km/h]（None は分岐器の制限なし）
    pub pass_speed_kmh: Option<f64>,
}

/// 駅の配線能力。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Capability {
    pub train_len_m: f64,
    pub entries_a: usize,
    pub entries_b: usize,
    /// 交換（複線などで単線の交換が当てはまらないときは None）
    pub cross: Option<CrossCap>,
    /// A 側から B 側へ向かう列車の追越し
    pub overtake_ab: Option<OvertakeCap>,
    pub overtake_ba: Option<OvertakeCap>,
    /// A 側から入って折り返せる番線
    pub turnback_a: Option<i64>,
    pub turnback_b: Option<i64>,
}

type Path = Vec<Travel>;

/// 過走余裕の長さ [m]（同時進入の判定、04章 §3.1）
pub const OVERLAP_M: f64 = 100.0;

impl CapInput<'_> {
    fn seg_ends(&self, t: Travel) -> Option<(NodeId, NodeId)> {
        let s = self.graph.segment(t.seg)?;
        Some((s.entry(t.dir), s.exit(t.dir)))
    }

    fn eff(&self, s: SegmentId) -> f64 {
        self.effective.get(&s).copied().unwrap_or(0.0)
    }

    /// `end` 側の入口：駅の外から駅の中へ入る、外側の線路の向き（境界ごとに1つ）。
    fn entries(&self, end: End) -> Vec<Travel> {
        let mut out = BTreeSet::new();
        for s in self.inside {
            let Some(seg) = self.graph.segment(*s) else {
                continue;
            };
            for n in [seg.a, seg.b] {
                if (self.side_of)(n) != end {
                    continue;
                }
                for o in self.graph.segments_at(n) {
                    if self.inside.contains(&o) {
                        continue;
                    }
                    let Some(d) = self
                        .graph
                        .segment(o)
                        .and_then(|os| os.dir_from(n))
                        .map(Dir::reversed)
                    else {
                        continue;
                    };
                    let t = Travel { seg: o, dir: d };
                    if self.graph.next(t).iter().any(|x| self.inside.contains(&x.seg)) {
                        out.insert(t);
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    /// `t` を進むと `end` 側で駅の外へ出られるなら、出た先の線路。
    fn exit_to(&self, t: Travel, end: End) -> Option<SegmentId> {
        let (_, n) = self.seg_ends(t)?;
        if (self.side_of)(n) != end {
            return None;
        }
        self.graph
            .next(t)
            .into_iter()
            .map(|x| x.seg)
            .find(|s| !self.inside.contains(s))
    }

    /// 駅の中だけを、`forbid` の線路を通らずに `start` からたどる（親の表）。
    fn search(&self, start: Travel, forbid: &BTreeSet<SegmentId>) -> BTreeMap<Travel, Option<Travel>> {
        // 始点は駅の外の線路（入口）でもよい
        let mut seen = BTreeMap::new();
        if forbid.contains(&start.seg) {
            return seen;
        }
        seen.insert(start, None);
        let mut q = VecDeque::from([start]);
        while let Some(t) = q.pop_front() {
            for n in self.graph.next(t) {
                if self.inside.contains(&n.seg) && !forbid.contains(&n.seg) && !seen.contains_key(&n) {
                    seen.insert(n, Some(t));
                    q.push_back(n);
                }
            }
        }
        seen
    }

    fn path_to(parents: &BTreeMap<Travel, Option<Travel>>, t: Travel) -> Path {
        let mut p = vec![t];
        let mut cur = t;
        while let Some(Some(prev)) = parents.get(&cur) {
            p.push(*prev);
            cur = *prev;
        }
        p.reverse();
        p
    }

    /// 入口 `e` から止まれる番線（有効長 ≥ `len`）と、そこまでの経路。
    fn stops(&self, e: Travel, len: f64) -> Vec<(Travel, Path)> {
        let par = self.search(e, &BTreeSet::new());
        par.keys()
            .filter(|t| self.inside.contains(&t.seg) && self.eff(t.seg) + 1e-9 >= len)
            .map(|t| (*t, Self::path_to(&par, *t)))
            .collect()
    }

    /// `from` から `end` 側へ出る経路（`from` を含む）。
    fn exit_route(&self, from: Travel, end: End, forbid: &BTreeSet<SegmentId>) -> Option<Path> {
        let par = self.search(from, forbid);
        // 決定論のため、経路の短い順・状態の順で選ぶ
        let mut best: Option<Path> = None;
        for t in par.keys() {
            if self.exit_to(*t, end).is_some() {
                let p = Self::path_to(&par, *t);
                if best.as_ref().is_none_or(|b| p.len() < b.len()) {
                    best = Some(p);
                }
            }
        }
        best
    }

    /// 経路が通る節点（止まる線路の手前までの、各線路の出口の節点。最初は駅の境界）。
    fn nodes_of(&self, p: &Path) -> BTreeSet<NodeId> {
        let mut out = BTreeSet::new();
        for t in &p[..p.len().saturating_sub(1)] {
            if let Some((_, n)) = self.seg_ends(*t) {
                out.insert(n);
            }
        }
        out
    }

    /// 節点 `n` が、車止めで終わる短い線路（安全側線）へ分かれる分岐器か。
    fn has_safety_siding(&self, t: Travel) -> bool {
        let Some((_, n)) = self.seg_ends(t) else {
            return false;
        };
        if !matches!(self.graph.node(n).map(|x| &x.kind), Some(NodeKind::Switch(_))) {
            return false;
        }
        self.graph.next(t).into_iter().any(|x| {
            self.graph.segment(x.seg).is_some_and(|s| {
                s.length_m <= 150.0
                    && matches!(
                        self.graph.node(s.exit(x.dir)).map(|k| &k.kind),
                        Some(NodeKind::BufferStop)
                    )
            })
        })
    }

    /// 止まった線路 `t` の過走余裕（出口から [`OVERLAP_M`]）が、相手の経路の節点 `other` に
    /// かからないか。安全側線へ分かれる分岐器に達したら、そこで守られる。
    fn overlap_ok(&self, t: Travel, other: &BTreeSet<NodeId>) -> bool {
        // （線路の向き, その出口の節点までの距離）。同じ線路へより短い距離で着いたら再探索する
        let mut stack = vec![(t, 0.0)];
        let mut best: BTreeMap<Travel, f64> = BTreeMap::from([(t, 0.0)]);
        while let Some((cur, d)) = stack.pop() {
            if d > OVERLAP_M || best.get(&cur).is_some_and(|b| d > *b + 1e-9) {
                continue;
            }
            let Some((_, n)) = self.seg_ends(cur) else {
                continue;
            };
            let safe = self.has_safety_siding(cur);
            if other.contains(&n) && !safe {
                return false;
            }
            if safe {
                continue;
            }
            for nx in self.graph.next(cur) {
                let len = self.graph.segment(nx.seg).map_or(0.0, |s| s.length_m);
                let nd = d + len;
                if nd <= OVERLAP_M && best.get(&nx).is_none_or(|b| nd + 1e-9 < *b) {
                    best.insert(nx, nd);
                    stack.push((nx, nd));
                }
            }
        }
        true
    }

    /// 分岐器で反位（branches[1]）を通るか。通るならその節点。
    fn diverging_at(&self, a: Travel, b: Travel) -> Option<NodeId> {
        let (_, n) = self.seg_ends(a)?;
        match self.graph.node(n).map(|x| &x.kind) {
            Some(NodeKind::Switch(legs)) => {
                let rev = legs.branches.get(1).copied();
                (rev == Some(a.seg) || rev == Some(b.seg)).then_some(n)
            }
            _ => None,
        }
    }

    /// 経路の通過速度（反位を通る分岐器の制限の最小、なければ None）。
    fn pass_speed(&self, p: &Path) -> Option<f64> {
        p.windows(2)
            .filter_map(|w| self.diverging_at(w[0], w[1]))
            .map(|n| (self.switch_speed)(n))
            .reduce(f64::min)
    }

    /// 定位だけで `e` から `end` 側へ抜けられるか。
    fn straight_through(&self, e: Travel, end: End) -> bool {
        let mut seen = BTreeSet::from([e]);
        let mut q = VecDeque::from([e]);
        while let Some(t) = q.pop_front() {
            if self.exit_to(t, end).is_some() {
                return true;
            }
            for n in self.graph.next(t) {
                if self.inside.contains(&n.seg) && self.diverging_at(t, n).is_none() && seen.insert(n) {
                    q.push_back(n);
                }
            }
        }
        false
    }

    fn uses(p: &Path, s: SegmentId) -> bool {
        p.iter().any(|t| t.seg == s)
    }

    /// 交換（04章 §3.1）。
    pub fn cross(&self, len: f64) -> Option<CrossCap> {
        let (ea, eb) = (self.entries(End::A), self.entries(End::B));
        if ea.len() > 1 || eb.len() > 1 {
            return None;
        }
        let (Some(&a), Some(&b)) = (ea.first(), eb.first()) else {
            return Some(CrossCap {
                possible: false,
                simultaneous: false,
                through_track: false,
                pairs: vec![],
            });
        };
        let mut pairs = Vec::new();
        let mut simultaneous = false;
        for (ta, pa) in self.stops(a, len) {
            for (tb, pb) in self.stops(b, len) {
                if ta.seg == tb.seg {
                    continue;
                }
                // どちらかが先に入れば、後の列車の進入は先の列車の番線を通らない
                if Self::uses(&pb, ta.seg) && Self::uses(&pa, tb.seg) {
                    continue;
                }
                let out_a = self.exit_route(ta, End::B, &BTreeSet::from([tb.seg]));
                let out_b = self.exit_route(tb, End::A, &BTreeSet::from([ta.seg]));
                if out_a.is_none() || out_b.is_none() {
                    continue;
                }
                let segs_a: BTreeSet<_> = pa
                    .iter()
                    .map(|t| t.seg)
                    .filter(|s| self.inside.contains(s))
                    .collect();
                let disjoint = pb.iter().all(|t| !segs_a.contains(&t.seg));
                let (na, nb) = (self.nodes_of(&pa), self.nodes_of(&pb));
                let nodes_disjoint = na.is_disjoint(&nb);
                if disjoint && nodes_disjoint && self.overlap_ok(ta, &nb) && self.overlap_ok(tb, &na) {
                    simultaneous = true;
                }
                pairs.push((ta.seg.raw(), tb.seg.raw()));
            }
        }
        pairs.sort();
        pairs.dedup();
        let possible = !pairs.is_empty();
        Some(CrossCap {
            possible,
            simultaneous,
            through_track: possible && self.straight_through(a, End::B),
            pairs,
        })
    }

    /// 追越し（04章 §3.2）：`from` 側から入る列車。
    pub fn overtake(&self, from: End, len_wait: f64) -> Option<OvertakeCap> {
        let to = from.other();
        let mut best: Option<OvertakeCap> = None;
        for e in self.entries(from) {
            for (w, _) in self.stops(e, len_wait) {
                if self.exit_route(w, to, &BTreeSet::new()).is_none() {
                    continue;
                }
                let Some(r) = self.exit_route(e, to, &BTreeSet::from([w.seg])) else {
                    continue;
                };
                let cand = OvertakeCap {
                    wait: w.seg.raw(),
                    pass_speed_kmh: self.pass_speed(&r),
                };
                let better = match &best {
                    None => true,
                    Some(b) => match (cand.pass_speed_kmh, b.pass_speed_kmh) {
                        (None, Some(_)) => true,
                        (Some(x), Some(y)) => x > y,
                        _ => false,
                    },
                };
                if better {
                    best = Some(cand);
                }
            }
        }
        best
    }

    /// 折返し：`end` 側から入り、止まって向きを変え、`end` 側へ出られる番線。
    pub fn turnback(&self, end: End, len: f64) -> Option<i64> {
        let multi = self.entries(end).len() > 1;
        for e in self.entries(end) {
            let entered = Some(e.seg);
            let reaches_other = self.exit_route(e, end.other(), &BTreeSet::new()).is_some();
            for (t, _) in self.stops(e, len) {
                // 本線をふさぐ（反対側へ抜ける経路をすべてふさぐ）番線は使わない
                if reaches_other
                    && self
                        .exit_route(e, end.other(), &BTreeSet::from([t.seg]))
                        .is_none()
                {
                    continue;
                }
                let back = Travel {
                    seg: t.seg,
                    dir: t.dir.reversed(),
                };
                let Some(p) = self.exit_route(back, end, &BTreeSet::new()) else {
                    continue;
                };
                let out = p.last().and_then(|x| self.exit_to(*x, end));
                // 複線では、入ってきた線路と別の線路で出る
                if multi && out == entered {
                    continue;
                }
                return Some(t.seg.raw());
            }
        }
        None
    }

    /// すべての判定。
    pub fn evaluate(&self, train_len_m: f64) -> Capability {
        Capability {
            train_len_m,
            entries_a: self.entries(End::A).len(),
            entries_b: self.entries(End::B).len(),
            cross: self.cross(train_len_m),
            overtake_ab: self.overtake(End::A, train_len_m),
            overtake_ba: self.overtake(End::B, train_len_m),
            turnback_a: self.turnback(End::A, train_len_m),
            turnback_b: self.turnback(End::B, train_len_m),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use rail_core::geo::LonLat;
    use rail_track::SwitchLegs;

    /// 抽象的な配線を組み立てる（座標は x を経度に入れるだけ）。
    struct B {
        g: TrackGraph,
    }

    impl B {
        fn node(&mut self, x: f64, kind: NodeKind) -> NodeId {
            self.g.add_node(LonLat::new(x, 0.0), kind)
        }
        fn seg(&mut self, a: NodeId, b: NodeId, len: f64) -> SegmentId {
            self.g.add_segment(a, b, len).unwrap()
        }
        fn switch(&mut self, n: NodeId, toe: SegmentId, normal: SegmentId, reverse: SegmentId) {
            self.g
                .set_kind(
                    n,
                    NodeKind::Switch(SwitchLegs {
                        toe,
                        branches: vec![normal, reverse],
                    }),
                )
                .unwrap();
        }
    }

    /// 単線の行違い駅：外 0—W—（本線 M・待避線 L）—E—外
    fn passing(len_main: f64, len_loop: f64) -> (TrackGraph, BTreeSet<SegmentId>, SegmentId, SegmentId) {
        let mut b = B { g: TrackGraph::new() };
        let o1 = b.node(0.0, NodeKind::Plain);
        let w = b.node(1.0, NodeKind::Plain);
        let e = b.node(2.0, NodeKind::Plain);
        let o2 = b.node(3.0, NodeKind::Plain);
        let out_w = b.seg(o1, w, 1000.0);
        let m = b.seg(w, e, len_main);
        let l = b.seg(w, e, len_loop);
        let out_e = b.seg(e, o2, 1000.0);
        b.switch(w, out_w, m, l);
        b.switch(e, out_e, m, l);
        (b.g, BTreeSet::from([m, l]), m, l)
    }

    fn eval(g: &TrackGraph, inside: &BTreeSet<SegmentId>, len: f64) -> Capability {
        let effective: BTreeMap<_, _> = inside
            .iter()
            .map(|s| (*s, g.segment(*s).unwrap().length_m))
            .collect();
        let side = |n: NodeId| {
            if g.node(n).unwrap().pos.lon < 1.5 {
                End::A
            } else {
                End::B
            }
        };
        let speed = |_n: NodeId| 35.0;
        CapInput {
            graph: g,
            inside,
            effective: &effective,
            side_of: &side,
            switch_speed: &speed,
        }
        .evaluate(len)
    }

    #[test]
    fn passing_loop_crosses_and_overtakes() {
        let (g, inside, m, l) = passing(400.0, 400.0);
        let c = eval(&g, &inside, 200.0);
        assert_eq!((c.entries_a, c.entries_b), (1, 1));
        let x = c.cross.unwrap();
        assert!(x.possible && x.through_track);
        // 両端の分岐器を共用するので同時進入はできない
        assert!(!x.simultaneous);
        assert_eq!(x.pairs, vec![(m.raw(), l.raw()), (l.raw(), m.raw())]);
        // 待避線で待ち、本線（定位）を制限なしで通過
        assert_eq!(
            c.overtake_ab,
            Some(OvertakeCap {
                wait: l.raw(),
                pass_speed_kmh: None
            })
        );
        assert!(c.overtake_ba.is_some());
        assert!(c.turnback_a.is_some() && c.turnback_b.is_some());
    }

    #[test]
    fn short_tracks_cannot_cross() {
        // 待避線の有効長が列車より短い
        let (g, inside, _, _) = passing(400.0, 150.0);
        let x = eval(&g, &inside, 200.0).cross.unwrap();
        assert!(!x.possible && !x.through_track);
        // 本線だけの駅（分岐器なし）も交換できない
        let mut b = B { g: TrackGraph::new() };
        let o1 = b.node(0.0, NodeKind::Plain);
        let w = b.node(1.0, NodeKind::Plain);
        let e = b.node(2.0, NodeKind::Plain);
        let o2 = b.node(3.0, NodeKind::Plain);
        b.seg(o1, w, 100.0);
        let m = b.seg(w, e, 400.0);
        b.seg(e, o2, 100.0);
        let c = eval(&b.g, &BTreeSet::from([m]), 200.0);
        assert!(!c.cross.unwrap().possible);
        assert!(c.overtake_ab.is_none() && c.turnback_a.is_none());
    }
}

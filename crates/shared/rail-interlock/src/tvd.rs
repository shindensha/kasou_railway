//! 軌道回路（TVD：列車検知区間、04章 §4.1、SIG-001、T-207）。
//!
//! 軌道回路は保存せず、継目（[`crate::Joint`]）で線路を区切ってつながった部分として毎回求める。
//! こうすると「どの線路の位置も、ちょうど1つの軌道回路に属する」が作り方の上で必ず成り立つ
//! （手動で継目を足すと分割、消すと結合になる）。
//!
//! - 継目が線路の途中なら、そこで線路を切る
//! - 継目が線路の端（0.5 m 以内）なら、その端の節点との間を切る
//! - 分岐器・平面交差の節点では、切られていない脚をすべて同じ軌道回路にする（分岐器全体が1つの軌道回路）
//!
//! trace: T-207

use crate::model::Loc;
use rail_track::{NodeId, NodeKind, SegmentId, TrackGraph};
use serde::Serialize;
use std::collections::BTreeMap;

/// 線路の端とみなす距離 [m]
pub const END_EPS_M: f64 = 0.5;
/// 同じ所とみなす継目の間隔 [m]
pub const SAME_M: f64 = 0.5;

/// 線路の一部 [from_m, to_m]。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Piece {
    pub seg: SegmentId,
    pub from_m: f64,
    pub to_m: f64,
}

/// 軌道回路。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tvd {
    /// 番号（0 から。線路 ID と位置の小さい順）
    pub index: usize,
    pub name: String,
    pub pieces: Vec<Piece>,
    /// 含む分岐器・平面交差
    pub nodes: Vec<NodeId>,
    pub length_m: f64,
}

/// 線路網全体の軌道回路。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TvdMap {
    pub tvds: Vec<Tvd>,
    /// 線路ごとの区切り（from, to, 軌道回路の番号）
    #[serde(skip)]
    by_seg: BTreeMap<SegmentId, Vec<(f64, f64, usize)>>,
}

struct Uf(Vec<usize>);

impl Uf {
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0[ra.max(rb)] = ra.min(rb);
        }
    }
}

impl TvdMap {
    /// 継目から軌道回路を作る。
    pub fn build<'a>(g: &TrackGraph, joints: impl IntoIterator<Item = &'a Loc>) -> TvdMap {
        let mut cuts: BTreeMap<SegmentId, Vec<f64>> = BTreeMap::new();
        for j in joints {
            cuts.entry(j.seg).or_default().push(j.at_m);
        }
        // 線路ごとの区切りと、端の切り離し
        let mut pieces: Vec<Piece> = Vec::new();
        // 線路 → （最初の部分、最後の部分、a 端を切る、b 端を切る）
        let mut ends: BTreeMap<SegmentId, (usize, usize, bool, bool)> = BTreeMap::new();
        for s in g.segments() {
            let len = s.length_m;
            let mut c: Vec<f64> = cuts.get(&s.id).cloned().unwrap_or_default();
            c.sort_by(f64::total_cmp);
            let cut_a = c.iter().any(|x| *x < END_EPS_M);
            let cut_b = c.iter().any(|x| *x > len - END_EPS_M);
            let mut inner: Vec<f64> = Vec::new();
            for x in c.into_iter().filter(|x| *x >= END_EPS_M && *x <= len - END_EPS_M) {
                if inner.last().is_none_or(|l| x - l > SAME_M) {
                    inner.push(x);
                }
            }
            let first = pieces.len();
            let mut prev = 0.0;
            for x in inner.into_iter().chain([len]) {
                pieces.push(Piece {
                    seg: s.id,
                    from_m: prev,
                    to_m: x,
                });
                prev = x;
            }
            ends.insert(s.id, (first, pieces.len() - 1, cut_a, cut_b));
        }
        let mut uf = Uf((0..pieces.len()).collect());
        // 節点でつなぐ
        let mut node_of: BTreeMap<NodeId, usize> = BTreeMap::new();
        for n in g.nodes() {
            if matches!(n.kind, NodeKind::BufferStop) {
                continue;
            }
            let mut at: Vec<usize> = Vec::new();
            for sid in g.segments_at(n.id) {
                let (Some(seg), Some(&(f, l, ca, cb))) = (g.segment(sid), ends.get(&sid)) else {
                    continue;
                };
                // 両端が同じ節点の線路（輪）も、それぞれの端を見る
                if seg.a == n.id && !ca {
                    at.push(f);
                }
                if seg.b == n.id && !cb {
                    at.push(l);
                }
            }
            for w in at.windows(2) {
                uf.union(w[0], w[1]);
            }
            if matches!(n.kind, NodeKind::Switch(_) | NodeKind::Crossing(_)) {
                // 脚がすべて切られていても、先端（最初の脚）の部分に属させる
                let rep = at.first().copied().or_else(|| {
                    let sid = match &n.kind {
                        NodeKind::Switch(legs) => Some(legs.toe),
                        _ => g.segments_at(n.id).first().copied(),
                    }?;
                    let seg = g.segment(sid)?;
                    let &(f, l, _, _) = ends.get(&sid)?;
                    Some(if seg.a == n.id { f } else { l })
                });
                if let Some(r) = rep {
                    node_of.insert(n.id, r);
                }
            }
        }
        // つながった部分 → 軌道回路（部分の並び＝線路 ID・位置の順なので、番号は決定論）
        let mut index_of_root: BTreeMap<usize, usize> = BTreeMap::new();
        let mut tvds: Vec<Tvd> = Vec::new();
        let mut piece_tvd = vec![0usize; pieces.len()];
        for (i, p) in pieces.iter().enumerate() {
            let r = uf.find(i);
            let k = *index_of_root.entry(r).or_insert_with(|| {
                tvds.push(Tvd {
                    index: tvds.len(),
                    name: format!("{}T", tvds.len() + 1),
                    pieces: vec![],
                    nodes: vec![],
                    length_m: 0.0,
                });
                tvds.len() - 1
            });
            piece_tvd[i] = k;
            tvds[k].pieces.push(*p);
            tvds[k].length_m += p.to_m - p.from_m;
        }
        for (n, p) in node_of {
            let k = piece_tvd[p];
            tvds[k].nodes.push(n);
        }
        let mut by_seg: BTreeMap<SegmentId, Vec<(f64, f64, usize)>> = BTreeMap::new();
        for (i, p) in pieces.iter().enumerate() {
            by_seg
                .entry(p.seg)
                .or_default()
                .push((p.from_m, p.to_m, piece_tvd[i]));
        }
        TvdMap { tvds, by_seg }
    }

    /// 位置の軌道回路（継目ちょうどの位置は、a 端に近い側）。
    pub fn at(&self, loc: Loc) -> Option<usize> {
        self.by_seg
            .get(&loc.seg)?
            .iter()
            .find(|(f, t, _)| loc.at_m >= *f - 1e-9 && loc.at_m <= *t + 1e-9)
            .map(|x| x.2)
    }

    /// 線路の区切り（from, to, 軌道回路の番号）。
    pub fn pieces_of(&self, s: SegmentId) -> &[(f64, f64, usize)] {
        self.by_seg.get(&s).map(Vec::as_slice).unwrap_or(&[])
    }

    /// 分岐器・平面交差の軌道回路。
    pub fn of_node(&self, n: NodeId) -> Option<usize> {
        self.tvds.iter().position(|t| t.nodes.contains(&n))
    }

    /// 検査（AC-04-2）：すべての線路が隙間・重なりなく区切られ、各部分がちょうど1つの軌道回路に属する。
    pub fn check_cover(&self, g: &TrackGraph) -> Result<(), String> {
        let mut total = 0.0;
        for s in g.segments() {
            let ps = self.pieces_of(s.id);
            if ps.is_empty() {
                return Err(format!("線路 {} がどの軌道回路にも属していません", s.id.raw()));
            }
            let mut x = 0.0;
            for (f, t, k) in ps {
                if (f - x).abs() > 1e-6 || t < f {
                    return Err(format!(
                        "線路 {} の {x:.1} m の所で区切りに隙間か重なりがあります",
                        s.id.raw()
                    ));
                }
                let owners = self
                    .tvds
                    .iter()
                    .filter(|tv| {
                        tv.pieces
                            .iter()
                            .any(|p| p.seg == s.id && (p.from_m - f).abs() < 1e-9)
                    })
                    .count();
                if owners != 1 || *k >= self.tvds.len() {
                    return Err(format!(
                        "線路 {} の {f:.1} m からの部分が {owners} 個の軌道回路に属しています",
                        s.id.raw()
                    ));
                }
                x = *t;
            }
            if (x - s.length_m).abs() > 1e-6 {
                return Err(format!("線路 {} の終わりまで区切られていません", s.id.raw()));
            }
            total += s.length_m;
        }
        let sum: f64 = self.tvds.iter().map(|t| t.length_m).sum();
        if (sum - total).abs() > 1e-6 * total.max(1.0) {
            return Err(format!(
                "軌道回路の長さの合計（{sum:.1} m）が線路の長さの合計（{total:.1} m）と違います"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use super::*;
    use rail_core::geo::LonLat;
    use rail_track::SwitchLegs;

    /// 行違い駅：本線 a─S1─(本線 1000m)─S2─b、副本線 S1─S2。S1・S2 の外に 2000 m の線路。
    pub(crate) fn passing_loop() -> (TrackGraph, [SegmentId; 4], [NodeId; 2]) {
        let mut g = TrackGraph::new();
        let p = LonLat::new(0.0, 0.0);
        let a = g.add_node(p, NodeKind::BufferStop);
        let s1 = g.add_node(p, NodeKind::Plain);
        let s2 = g.add_node(p, NodeKind::Plain);
        let b = g.add_node(p, NodeKind::BufferStop);
        let out_a = g.add_segment(a, s1, 2000.0).unwrap();
        let main = g.add_segment(s1, s2, 1000.0).unwrap();
        let side = g.add_segment(s1, s2, 1010.0).unwrap();
        let out_b = g.add_segment(s2, b, 2000.0).unwrap();
        g.set_kind(
            s1,
            NodeKind::Switch(SwitchLegs {
                toe: out_a,
                branches: vec![main, side],
            }),
        )
        .unwrap();
        g.set_kind(
            s2,
            NodeKind::Switch(SwitchLegs {
                toe: out_b,
                branches: vec![main, side],
            }),
        )
        .unwrap();
        (g, [out_a, main, side, out_b], [s1, s2])
    }

    fn loc(seg: SegmentId, at_m: f64) -> Loc {
        Loc { seg, at_m }
    }

    #[test]
    fn no_joints_is_one_tvd() {
        let (g, _, _) = passing_loop();
        let m = TvdMap::build(&g, []);
        assert_eq!(m.tvds.len(), 1);
        assert!(m.check_cover(&g).is_ok());
        assert_eq!(m.tvds[0].nodes.len(), 2);
    }

    #[test]
    fn joints_split_and_switch_keeps_its_legs() {
        let (g, [out_a, main, side, out_b], [s1, s2]) = passing_loop();
        // S1・S2 のまわりの継目（先端側 5 m、分岐側 60 m）＋ 駅の外に1か所
        let js = [
            loc(out_a, 1995.0),
            loc(main, 60.0),
            loc(side, 60.0),
            loc(main, 940.0),
            loc(side, 950.0),
            loc(out_b, 5.0),
            loc(out_a, 1000.0),
        ];
        let m = TvdMap::build(&g, js.iter());
        assert!(m.check_cover(&g).is_ok());
        // out_a の2つ（0〜1000、1000〜1995）、S1 の分岐器、本線・副本線の番線、S2 の分岐器、out_b の残り
        assert_eq!(m.tvds.len(), 7);
        let w1 = m.of_node(s1).unwrap();
        let w2 = m.of_node(s2).unwrap();
        assert_ne!(w1, w2);
        // 分岐器の軌道回路は 3 本の脚を含む：5 + 60 + 60 m
        assert!((m.tvds[w1].length_m - 125.0).abs() < 1e-9);
        assert_eq!(m.at(loc(main, 30.0)), Some(w1));
        assert_eq!(m.at(loc(side, 30.0)), Some(w1));
        assert_eq!(m.at(loc(out_a, 1998.0)), Some(w1));
        assert_ne!(m.at(loc(main, 500.0)), m.at(loc(side, 500.0)));
        // 継目を1つ消すと結合（副本線の S2 側を消す → 副本線の番線が S2 の分岐器とつながる）
        let m2 = TvdMap::build(&g, js.iter().filter(|j| !(j.seg == side && j.at_m > 900.0)));
        assert_eq!(m2.tvds.len(), 6);
        assert_eq!(m2.at(loc(side, 500.0)), m2.of_node(s2));
        assert!(m2.check_cover(&g).is_ok());
    }

    #[test]
    fn joint_at_segment_end_detaches_node() {
        let (g, [out_a, main, side, _], [s1, _]) = passing_loop();
        // 副本線の a 端（S1）ちょうどの継目：副本線は S1 の分岐器から離れる
        let m = TvdMap::build(&g, [loc(side, 0.0), loc(side, 1010.0)].iter());
        assert!(m.check_cover(&g).is_ok());
        assert_eq!(m.tvds.len(), 2);
        assert_eq!(m.at(loc(out_a, 10.0)), m.of_node(s1));
        assert_eq!(m.at(loc(main, 10.0)), m.of_node(s1));
        assert_ne!(m.at(loc(side, 10.0)), m.of_node(s1));
        // 近すぎる継目は1つにまとめる
        let m3 = TvdMap::build(&g, [loc(main, 500.0), loc(main, 500.3)].iter());
        assert_eq!(m3.pieces_of(main).len(), 2);
    }
}

//! 線路網の編集操作（T-111・T-112）：線路の分割、分岐器の挿入（接続・分岐）、渡り線、保存データからの復元。
//!
//! - 分割：線路 `s` を途中の点で2本にする。前半は `s` の ID のまま（a 側）、後半を新しい線路にする
//! - 接続・分岐（§7）：分割した点を分岐器にし、新しい線路をつなぐ。分岐の向きは新線の進行方向で決める
//! - 渡り線（§7）：並行する2本の間に分岐器2つと短い線路を入れる（片渡り。両渡りは向きの違う片渡りを2組）
//!
//! trace: T-111, T-112

use crate::graph::{CrossingLegs, Dir, Node, NodeKind, Segment, SwitchLegs, TrackError, TrackGraph};
use crate::{NodeId, SegmentId};
use rail_core::geo::LonLat;
use rail_core::id::IdGen;
use std::collections::{BTreeMap, BTreeSet};

impl TrackGraph {
    /// 保存データ（ノードと線路の一覧）から線路網を作り直す。ID の払い出しは最大値の次から。
    pub fn from_parts(nodes: Vec<Node>, segments: Vec<Segment>) -> Result<Self, TrackError> {
        let mut g = TrackGraph::default();
        let mut max_n = 0;
        for n in nodes {
            max_n = max_n.max(n.id.raw());
            g.incident.entry(n.id).or_default();
            g.nodes.insert(n.id, n);
        }
        let mut max_s = 0;
        for s in segments {
            for n in [s.a, s.b] {
                if !g.nodes.contains_key(&n) {
                    return Err(TrackError::NoNode(n));
                }
            }
            if !(s.length_m.is_finite() && s.length_m > 0.0) {
                return Err(TrackError::BadLength(s.length_m));
            }
            max_s = max_s.max(s.id.raw());
            g.incident.entry(s.a).or_default().insert(s.id);
            g.incident.entry(s.b).or_default().insert(s.id);
            g.segments.insert(s.id, s);
        }
        g.node_ids = IdGen::starting_at(max_n + 1);
        g.seg_ids = IdGen::starting_at(max_s + 1);
        Ok(g)
    }

    /// 線路 `s` を、a から `offset_m` の点 `pos` で2本に分ける。前半（a〜新ノード）は `s` のまま、
    /// 後半（新ノード〜b）を新しい線路として返す。b 側の分岐器の脚は後半に付け替える。
    pub fn split_segment(
        &mut self,
        s: SegmentId,
        offset_m: f64,
        pos: LonLat,
    ) -> Result<(NodeId, SegmentId), TrackError> {
        let seg = self.segments.get(&s).cloned().ok_or(TrackError::NoSegment(s))?;
        if !(offset_m.is_finite() && offset_m > 0.0 && offset_m < seg.length_m) {
            return Err(TrackError::BadOffset { seg: s, offset_m });
        }
        let n = self.add_node(pos, NodeKind::Plain);
        let rest = self.add_segment(n, seg.b, seg.length_m - offset_m)?;
        if let Some(r) = self.segments.get_mut(&rest) {
            r.attrs = seg.attrs.clone();
        }
        // s を前半に縮める
        if let Some(x) = self.segments.get_mut(&s) {
            x.b = n;
            x.length_m = offset_m;
        }
        if let Some(set) = self.incident.get_mut(&seg.b) {
            set.remove(&s);
        }
        self.incident.entry(n).or_default().insert(s);
        // b 側の分岐器・平面交差の脚の付け替え（自己ループで a == b の場合は a 側の脚は s のまま）
        if seg.a != seg.b {
            if let Some(node) = self.nodes.get_mut(&seg.b) {
                match &mut node.kind {
                    NodeKind::Switch(legs) => replace_leg(legs, s, rest),
                    NodeKind::Crossing(legs) => {
                        for p in &mut legs.pairs {
                            if p.0 == s {
                                p.0 = rest;
                            }
                            if p.1 == s {
                                p.1 = rest;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok((n, rest))
    }

    /// 2本の線路が交わる点（`s1` の a から `o1`、`s2` の a から `o2`）に平面交差（ダイヤモンドクロッシング）を入れる。
    /// 両方の線路を同じ新しいノードで分ける。返り値は（交差のノード、`s1` の後半、`s2` の後半）。
    pub fn insert_diamond(
        &mut self,
        s1: SegmentId,
        o1: f64,
        s2: SegmentId,
        o2: f64,
        pos: LonLat,
    ) -> Result<(NodeId, SegmentId, SegmentId), TrackError> {
        if s1 == s2 {
            return Err(TrackError::SameSegment(s1));
        }
        let len2 = self.segments.get(&s2).ok_or(TrackError::NoSegment(s2))?.length_m;
        if !(o2.is_finite() && o2 > 0.0 && o2 < len2) {
            return Err(TrackError::BadOffset {
                seg: s2,
                offset_m: o2,
            });
        }
        let (n, rest1) = self.split_segment(s1, o1, pos)?;
        let (n2, rest2) = self.split_segment(s2, o2, pos)?;
        // s2 の分割でできたノード n2 を n にまとめる
        if let Some(x) = self.segments.get_mut(&s2) {
            x.b = n;
        }
        if let Some(x) = self.segments.get_mut(&rest2) {
            x.a = n;
        }
        self.incident.entry(n).or_default().extend([s2, rest2]);
        self.incident.remove(&n2);
        self.nodes.remove(&n2);
        self.set_kind(
            n,
            NodeKind::Crossing(CrossingLegs {
                pairs: [(s1, rest1), (s2, rest2)],
            }),
        )?;
        Ok((n, rest1, rest2))
    }

    /// 線路 `s` の途中（a から `offset_m`、位置 `pos`）に分岐器を入れ、`to` へ向かう新しい線路（長さ `branch_len_m`）を
    /// つなぐ（§7 の接続・分岐）。`toward` は新線が分かれていく向き：`AtoB` なら b 側へ分かれる（a 側が分岐器の先端）。
    /// 返り値は（分岐器のノード、分割でできた後半の線路、新しい線路）。
    pub fn insert_junction(
        &mut self,
        s: SegmentId,
        offset_m: f64,
        pos: LonLat,
        to: NodeId,
        branch_len_m: f64,
        toward: Dir,
    ) -> Result<(NodeId, SegmentId, SegmentId), TrackError> {
        if !self.nodes.contains_key(&to) {
            return Err(TrackError::NoNode(to));
        }
        if !(branch_len_m.is_finite() && branch_len_m > 0.0) {
            return Err(TrackError::BadLength(branch_len_m));
        }
        let (n, rest) = self.split_segment(s, offset_m, pos)?;
        let branch = self.add_segment(n, to, branch_len_m)?;
        let attrs = self.segments.get(&s).map(|x| x.attrs.clone()).unwrap_or_default();
        if let Some(b) = self.segments.get_mut(&branch) {
            b.attrs = attrs;
        }
        let (toe, normal) = match toward {
            Dir::AtoB => (s, rest),
            Dir::BtoA => (rest, s),
        };
        self.set_kind(
            n,
            NodeKind::Switch(SwitchLegs {
                toe,
                branches: vec![normal, branch],
            }),
        )?;
        Ok((n, rest, branch))
    }

    /// 並行する2本（どちらも a→b が同じ向き）の間に片渡り線を入れる。`s1` の `o1` から、進行方向（a→b）に進んで
    /// `s2` の `o2` に入る。返り値は（`s1` 側の分岐器、`s2` 側の分岐器、渡り線）。
    #[allow(clippy::too_many_arguments)]
    pub fn insert_crossover(
        &mut self,
        s1: SegmentId,
        o1: f64,
        p1: LonLat,
        s2: SegmentId,
        o2: f64,
        p2: LonLat,
        len_m: f64,
    ) -> Result<(NodeId, NodeId, SegmentId), TrackError> {
        if s1 == s2 {
            return Err(TrackError::SameSegment(s1));
        }
        if !(len_m.is_finite() && len_m > 0.0) {
            return Err(TrackError::BadLength(len_m));
        }
        for (s, o) in [(s1, o1), (s2, o2)] {
            let seg = self.segments.get(&s).ok_or(TrackError::NoSegment(s))?;
            if !(o.is_finite() && o > 0.0 && o < seg.length_m) {
                return Err(TrackError::BadOffset { seg: s, offset_m: o });
            }
        }
        let (n1, rest1) = self.split_segment(s1, o1, p1)?;
        let (n2, rest2) = self.split_segment(s2, o2, p2)?;
        let x = self.add_segment(n1, n2, len_m)?;
        let attrs = self
            .segments
            .get(&s1)
            .map(|a| a.attrs.clone())
            .unwrap_or_default();
        if let Some(seg) = self.segments.get_mut(&x) {
            seg.attrs = attrs;
        }
        // s1 側：手前（s1）から来て、まっすぐ（rest1）か渡り線（x）へ
        self.set_kind(
            n1,
            NodeKind::Switch(SwitchLegs {
                toe: s1,
                branches: vec![rest1, x],
            }),
        )?;
        // s2 側：渡り線から来た列車は先（rest2）へ。手前（s2）からも先へ
        self.set_kind(
            n2,
            NodeKind::Switch(SwitchLegs {
                toe: rest2,
                branches: vec![s2, x],
            }),
        )?;
        Ok((n1, n2, x))
    }

    /// ノードの位置を変える（線形の端を動かしたとき）。
    pub fn set_node_pos(&mut self, n: NodeId, pos: LonLat) -> Result<(), TrackError> {
        self.nodes.get_mut(&n).ok_or(TrackError::NoNode(n))?.pos = pos;
        Ok(())
    }

    /// 2つの普通の接続点（それぞれちょうど2本）を1つの平面交差にまとめる。`drop` の線路は `keep` につなぎ替える。
    /// 交差の組は、それぞれのノードでつながっていた2本。
    pub fn join_as_crossing(&mut self, keep: NodeId, drop: NodeId) -> Result<(), TrackError> {
        let pair = |g: &TrackGraph, n: NodeId| -> Result<(SegmentId, SegmentId), TrackError> {
            let node = g.nodes.get(&n).ok_or(TrackError::NoNode(n))?;
            let segs = g.segments_at(n);
            if node.kind != NodeKind::Plain || segs.len() != 2 {
                return Err(TrackError::NodeInUse {
                    node: n,
                    count: segs.len(),
                });
            }
            Ok((segs[0], segs[1]))
        };
        let p1 = pair(self, keep)?;
        let p2 = pair(self, drop)?;
        for s in [p2.0, p2.1] {
            if let Some(x) = self.segments.get_mut(&s) {
                if x.a == drop {
                    x.a = keep;
                }
                if x.b == drop {
                    x.b = keep;
                }
            }
            self.incident.entry(keep).or_default().insert(s);
        }
        self.incident.remove(&drop);
        self.nodes.remove(&drop);
        self.set_kind(keep, NodeKind::Crossing(CrossingLegs { pairs: [p1, p2] }))
    }

    /// 線路の実長を変える（線形を変えたとき）。
    pub fn set_length(&mut self, s: SegmentId, length_m: f64) -> Result<(), TrackError> {
        if !(length_m.is_finite() && length_m > 0.0) {
            return Err(TrackError::BadLength(length_m));
        }
        self.segments
            .get_mut(&s)
            .ok_or(TrackError::NoSegment(s))?
            .length_m = length_m;
        Ok(())
    }

    /// 線路を取り除き、つながる線路がなくなったノードも消す（下書きの確定を取り消すときなど）。
    pub fn remove_segments(&mut self, ids: &[SegmentId]) -> Result<(), TrackError> {
        let mut touched = BTreeSet::new();
        for s in ids {
            let seg = self.remove_segment(*s)?;
            touched.insert(seg.a);
            touched.insert(seg.b);
        }
        for n in touched {
            if self.incident.get(&n).is_some_and(|x| x.is_empty()) {
                self.remove_node(n)?;
            }
        }
        Ok(())
    }

    /// ノード ID → 線路 ID の対応（保存用の逆引き）。
    pub fn incident_map(&self) -> BTreeMap<NodeId, Vec<SegmentId>> {
        self.incident
            .iter()
            .map(|(k, v)| (*k, v.iter().copied().collect()))
            .collect()
    }
}

fn replace_leg(legs: &mut SwitchLegs, from: SegmentId, to: SegmentId) {
    if legs.toe == from {
        legs.toe = to;
    }
    for b in &mut legs.branches {
        if *b == from {
            *b = to;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Travel;
    use crate::validate::IssueKind;

    fn p(x: f64, y: f64) -> LonLat {
        LonLat::new(139.0 + x * 0.001, 35.0 + y * 0.001)
    }

    fn line(g: &mut TrackGraph, y: f64, len: f64) -> SegmentId {
        let a = g.add_node(p(0.0, y), NodeKind::BufferStop);
        let b = g.add_node(p(10.0, y), NodeKind::BufferStop);
        g.add_segment(a, b, len).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn split_keeps_first_half_and_moves_switch_leg() {
        let mut g = TrackGraph::new();
        let s = line(&mut g, 0.0, 1000.0);
        let b = g.segment(s).map(|x| x.b).unwrap_or_else(|| panic!());
        let (n, rest) = g
            .split_segment(s, 300.0, p(3.0, 0.0))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(g.segment(s).map(|x| (x.b, x.length_m)), Some((n, 300.0)));
        assert_eq!(
            g.segment(rest).map(|x| (x.a, x.b, x.length_m)),
            Some((n, b, 700.0))
        );
        assert!(g.validate().is_empty(), "{:?}", g.validate());
        assert!(matches!(
            g.split_segment(s, 300.0, p(0.0, 0.0)),
            Err(TrackError::BadOffset { .. })
        ));
        // 端が分岐器なら脚を付け替える
        let mut g = TrackGraph::new();
        let a = g.add_node(p(0.0, 0.0), NodeKind::BufferStop);
        let sw = g.add_node(p(5.0, 0.0), NodeKind::Plain);
        let c = g.add_node(p(9.0, 0.0), NodeKind::BufferStop);
        let d = g.add_node(p(9.0, 1.0), NodeKind::BufferStop);
        let s1 = g.add_segment(a, sw, 500.0).unwrap_or_else(|e| panic!("{e}"));
        let s2 = g.add_segment(sw, c, 400.0).unwrap_or_else(|e| panic!("{e}"));
        let s3 = g.add_segment(sw, d, 400.0).unwrap_or_else(|e| panic!("{e}"));
        g.set_kind(
            sw,
            NodeKind::Switch(SwitchLegs {
                toe: s1,
                branches: vec![s2, s3],
            }),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let (_, rest) = g
            .split_segment(s1, 100.0, p(1.0, 0.0))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            g.node(sw).map(|x| x.kind.clone()),
            Some(NodeKind::Switch(SwitchLegs {
                toe: rest,
                branches: vec![s2, s3]
            }))
        );
        assert!(g.validate().is_empty(), "{:?}", g.validate());
    }

    #[test]
    fn junction_connects_lines_and_routes_cross_over() {
        // 本線 A（a→b）の途中から、b 側へ分かれて支線 B へ
        let mut g = TrackGraph::new();
        let main = line(&mut g, 0.0, 2000.0);
        let end = g.add_node(p(9.0, 3.0), NodeKind::BufferStop);
        let (sw, rest, br) = g
            .insert_junction(main, 800.0, p(4.0, 0.0), end, 900.0, Dir::AtoB)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(g.validate().is_empty(), "{:?}", g.validate());
        assert_eq!(
            g.node(sw).map(|x| x.kind.clone()),
            Some(NodeKind::Switch(SwitchLegs {
                toe: main,
                branches: vec![rest, br]
            }))
        );
        // 本線の起点から支線の終点へ行ける（路線をまたぐ経路探索）
        let r = g
            .route(
                Travel {
                    seg: main,
                    dir: Dir::AtoB,
                },
                br,
            )
            .unwrap_or_default();
        assert_eq!(r.iter().map(|t| t.seg).collect::<Vec<_>>(), vec![main, br]);
        // 支線から本線の先（rest）へは直接行けない（折り返しが要る）
        assert!(g
            .route(
                Travel {
                    seg: br,
                    dir: Dir::BtoA
                },
                rest
            )
            .is_none());
        // 逆向きの分岐（a 側へ分かれる）
        let mut g2 = TrackGraph::new();
        let m2 = line(&mut g2, 0.0, 2000.0);
        let e2 = g2.add_node(p(1.0, 3.0), NodeKind::BufferStop);
        let (sw2, rest2, br2) = g2
            .insert_junction(m2, 800.0, p(4.0, 0.0), e2, 900.0, Dir::BtoA)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            g2.node(sw2).map(|x| x.kind.clone()),
            Some(NodeKind::Switch(SwitchLegs {
                toe: rest2,
                branches: vec![m2, br2]
            }))
        );
        assert!(g2
            .route(
                Travel {
                    seg: rest2,
                    dir: Dir::BtoA
                },
                br2
            )
            .is_some());
    }

    #[test]
    fn crossover_between_parallel_tracks() {
        let mut g = TrackGraph::new();
        let up = line(&mut g, 0.0, 2000.0);
        let down = line(&mut g, 0.004, 2000.0);
        let (n1, n2, x) = g
            .insert_crossover(up, 900.0, p(4.5, 0.0), down, 960.0, p(4.8, 0.004), 61.0)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(g.validate().is_empty(), "{:?}", g.validate());
        assert!(matches!(g.node(n1).map(|n| &n.kind), Some(NodeKind::Switch(_))));
        assert!(matches!(g.node(n2).map(|n| &n.kind), Some(NodeKind::Switch(_))));
        // 上り線の起点から、渡り線を通って下り線の先へ
        let down_rest = g
            .segments()
            .filter(|s| s.a == n2)
            .map(|s| s.id)
            .find(|s| *s != x)
            .unwrap_or_else(|| panic!());
        let r = g
            .route(
                Travel {
                    seg: up,
                    dir: Dir::AtoB,
                },
                down_rest,
            )
            .unwrap_or_default();
        assert_eq!(
            r.iter().map(|t| t.seg).collect::<Vec<_>>(),
            vec![up, x, down_rest]
        );
        // 下り線の手前から渡り線へは入れない（片渡りは一方向）
        assert!(!g
            .next(Travel {
                seg: down,
                dir: Dir::AtoB
            })
            .iter()
            .any(|t| t.seg == x));
        // 両渡り：向きの違う片渡りをもう1組（下り線→上り線）
        let up_rest = g
            .segments()
            .filter(|s| s.a == n1)
            .map(|s| s.id)
            .find(|s| *s != x)
            .unwrap_or_else(|| panic!());
        let (_, _, x2) = g
            .insert_crossover(down_rest, 100.0, p(5.3, 0.004), up_rest, 160.0, p(5.6, 0.0), 61.0)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(g.validate().is_empty(), "{:?}", g.validate());
        assert!(g
            .next(Travel {
                seg: down_rest,
                dir: Dir::AtoB
            })
            .iter()
            .any(|t| t.seg == x2));
        assert!(matches!(
            g.insert_crossover(up, 10.0, p(0.0, 0.0), up, 20.0, p(0.0, 0.0), 5.0),
            Err(TrackError::SameSegment(_))
        ));
    }

    #[test]
    fn rebuild_from_parts() {
        let mut g = TrackGraph::new();
        let main = line(&mut g, 0.0, 2000.0);
        let end = g.add_node(p(9.0, 3.0), NodeKind::BufferStop);
        g.insert_junction(main, 800.0, p(4.0, 0.0), end, 900.0, Dir::AtoB)
            .unwrap_or_else(|e| panic!("{e}"));
        let back = TrackGraph::from_parts(g.nodes().cloned().collect(), g.segments().cloned().collect())
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(back.incident_map(), g.incident_map());
        assert!(back.validate().is_empty());
        // ID は続きから払い出す
        let mut back = back;
        let n = back.add_node(p(0.0, 9.0), NodeKind::BufferStop);
        assert!(g.node(n).is_none());
        // 壊れたデータは拒否
        let bad = TrackGraph::from_parts(vec![], g.segments().cloned().collect());
        assert!(matches!(bad, Err(TrackError::NoNode(_))));
        // 線路を消すと、孤立したノードも消える
        let mut g3 = TrackGraph::new();
        let s = line(&mut g3, 0.0, 100.0);
        g3.remove_segments(&[s]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(g3.nodes().count(), 0);
        assert!(!g.validate().iter().any(|i| i.kind == IssueKind::IsolatedEnd));
    }

    #[test]
    fn diamond_crossing_goes_straight_only() {
        let mut g = TrackGraph::new();
        let ew = line(&mut g, 0.0, 2000.0);
        let a = g.add_node(p(5.0, -5.0), NodeKind::BufferStop);
        let b = g.add_node(p(5.0, 5.0), NodeKind::BufferStop);
        let ns = g.add_segment(a, b, 1000.0).unwrap_or_else(|e| panic!("{e}"));
        let (n, ew2, ns2) = g
            .insert_diamond(ew, 1000.0, ns, 500.0, p(5.0, 0.0))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(g.validate().is_empty(), "{:?}", g.validate());
        assert_eq!(g.segments_at(n).len(), 4);
        // 東西は東西へ、南北は南北へ。曲がれない
        assert_eq!(
            g.next(Travel {
                seg: ew,
                dir: Dir::AtoB
            }),
            vec![Travel {
                seg: ew2,
                dir: Dir::AtoB
            }]
        );
        assert_eq!(
            g.next(Travel {
                seg: ns,
                dir: Dir::AtoB
            }),
            vec![Travel {
                seg: ns2,
                dir: Dir::AtoB
            }]
        );
        assert_eq!(
            g.next(Travel {
                seg: ns2,
                dir: Dir::BtoA
            }),
            vec![Travel {
                seg: ns,
                dir: Dir::BtoA
            }]
        );
        assert!(g
            .route(
                Travel {
                    seg: ew,
                    dir: Dir::AtoB
                },
                ns2
            )
            .is_none());
        // 交差の先の線路を分割しても脚が付け替わる
        let (_, tail) = g
            .split_segment(ew, 100.0, p(1.0, 0.0))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(g.validate().is_empty(), "{:?}", g.validate());
        assert_eq!(
            g.next(Travel {
                seg: tail,
                dir: Dir::AtoB
            }),
            vec![Travel {
                seg: ew2,
                dir: Dir::AtoB
            }]
        );
    }
}

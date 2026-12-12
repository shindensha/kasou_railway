use crate::attrs::{TrackAttrs, VehicleCompat};
use crate::{NodeId, SegmentId};
use rail_core::geo::LonLat;
use rail_core::id::IdGen;
use rail_core::{DomainError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// セグメント上の進行方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Dir {
    /// a → b
    AtoB,
    /// b → a
    BtoA,
}

impl Dir {
    pub fn reversed(self) -> Self {
        match self {
            Dir::AtoB => Dir::BtoA,
            Dir::BtoA => Dir::AtoB,
        }
    }
}

/// 分岐器の脚。`branches[0]` が定位、`[1]` が反位（三枝分岐器なら `[2]` も）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchLegs {
    pub toe: SegmentId,
    pub branches: Vec<SegmentId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    /// 普通の接続点（ちょうど2本をつなぐ）
    Plain,
    /// 車止め（1本だけがつながる行き止まり）
    BufferStop,
    /// 分岐器
    Switch(SwitchLegs),
    /// ダイヤモンドクロッシング（平面交差、T-109）：2組の線路がそれぞれ直進で通り抜ける。組の間は行き来できない
    Crossing(CrossingLegs),
}

/// 平面交差の脚：直進で通り抜ける2組。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossingLegs {
    pub pairs: [(SegmentId, SegmentId); 2],
}

impl CrossingLegs {
    /// `s` と組になる線路
    pub fn partner(&self, s: SegmentId) -> Option<SegmentId> {
        self.pairs.iter().find_map(|&(a, b)| {
            if a == s {
                Some(b)
            } else if b == s {
                Some(a)
            } else {
                None
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub pos: LonLat,
    pub kind: NodeKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub id: SegmentId,
    pub a: NodeId,
    pub b: NodeId,
    /// 実長 [m]（平面線形から計算した値のキャッシュ）
    pub length_m: f64,
    /// 軌間・電化などの属性（T-115）
    #[serde(default)]
    pub attrs: TrackAttrs,
}

impl Segment {
    /// 向き `dir` で進んだときに着くノード。
    pub fn exit(&self, dir: Dir) -> NodeId {
        match dir {
            Dir::AtoB => self.b,
            Dir::BtoA => self.a,
        }
    }
    /// 向き `dir` で進むときの出発ノード。
    pub fn entry(&self, dir: Dir) -> NodeId {
        self.exit(dir.reversed())
    }
    /// ノード `n` から出ていく向き（`n` がどちらの端でもなければ None）。
    pub fn dir_from(&self, n: NodeId) -> Option<Dir> {
        if n == self.a {
            Some(Dir::AtoB)
        } else if n == self.b {
            Some(Dir::BtoA)
        } else {
            None
        }
    }
}

/// 列車が「セグメントをこの向きに進んでいる」状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Travel {
    pub seg: SegmentId,
    pub dir: Dir,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TrackError {
    #[error("ノードがありません：{0}")]
    NoNode(NodeId),
    #[error("線路がありません：{0}")]
    NoSegment(SegmentId),
    #[error("線路の長さが正しくありません：{0}")]
    BadLength(f64),
    #[error("ノード {node} の線路がまだつながっています（{count} 本）")]
    NodeInUse { node: NodeId, count: usize },
    #[error("線路 {seg} の位置 {offset_m} m は端より内側でなければなりません")]
    BadOffset { seg: SegmentId, offset_m: f64 },
    #[error("同じ線路どうしは渡り線でつなげません：{0}")]
    SameSegment(SegmentId),
}

impl TrackError {
    pub fn to_domain(&self) -> DomainError {
        let (n, msg) = match self {
            TrackError::NoNode(_) => (1, "指定した点が見つかりません"),
            TrackError::NoSegment(_) => (2, "指定した線路が見つかりません"),
            TrackError::BadLength(_) => (3, "線路の長さが正しくありません"),
            TrackError::NodeInUse { .. } => (4, "線路がつながっている点は削除できません"),
            TrackError::BadOffset { .. } => (5, "線路の端に近すぎる位置は分割できません"),
            TrackError::SameSegment(_) => (6, "同じ線路どうしは渡り線でつなげません"),
        };
        DomainError::new(ErrorCode::new("TRK", n), msg).with_detail(self.to_string())
    }
}

/// 線路網。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrackGraph {
    pub(crate) nodes: BTreeMap<NodeId, Node>,
    pub(crate) segments: BTreeMap<SegmentId, Segment>,
    /// ノード → つながっている線路（順序を固定するため BTreeSet）
    pub(crate) incident: BTreeMap<NodeId, BTreeSet<SegmentId>>,
    pub(crate) node_ids: IdGen,
    pub(crate) seg_ids: IdGen,
}

impl TrackGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_node(&mut self, pos: LonLat, kind: NodeKind) -> NodeId {
        let id = NodeId::new(self.node_ids.next_raw());
        self.nodes.insert(id, Node { id, pos, kind });
        self.incident.entry(id).or_default();
        id
    }

    pub fn add_segment(&mut self, a: NodeId, b: NodeId, length_m: f64) -> Result<SegmentId, TrackError> {
        for n in [a, b] {
            if !self.nodes.contains_key(&n) {
                return Err(TrackError::NoNode(n));
            }
        }
        if !(length_m.is_finite() && length_m > 0.0) {
            return Err(TrackError::BadLength(length_m));
        }
        let id = SegmentId::new(self.seg_ids.next_raw());
        self.segments.insert(
            id,
            Segment {
                id,
                a,
                b,
                length_m,
                attrs: TrackAttrs::default(),
            },
        );
        self.incident.entry(a).or_default().insert(id);
        self.incident.entry(b).or_default().insert(id);
        Ok(id)
    }

    /// 線路の属性を変える（T-115）。
    pub fn set_attrs(&mut self, s: SegmentId, attrs: TrackAttrs) -> Result<(), TrackError> {
        self.segments.get_mut(&s).ok_or(TrackError::NoSegment(s))?.attrs = attrs;
        Ok(())
    }

    pub fn set_kind(&mut self, n: NodeId, kind: NodeKind) -> Result<(), TrackError> {
        self.nodes.get_mut(&n).ok_or(TrackError::NoNode(n))?.kind = kind;
        Ok(())
    }

    pub fn remove_segment(&mut self, s: SegmentId) -> Result<Segment, TrackError> {
        let seg = self.segments.remove(&s).ok_or(TrackError::NoSegment(s))?;
        for n in [seg.a, seg.b] {
            if let Some(set) = self.incident.get_mut(&n) {
                set.remove(&s);
            }
        }
        Ok(seg)
    }

    pub fn remove_node(&mut self, n: NodeId) -> Result<Node, TrackError> {
        let count = self.incident.get(&n).map(|s| s.len()).unwrap_or(0);
        if count > 0 {
            return Err(TrackError::NodeInUse { node: n, count });
        }
        self.incident.remove(&n);
        self.nodes.remove(&n).ok_or(TrackError::NoNode(n))
    }

    pub fn node(&self, n: NodeId) -> Option<&Node> {
        self.nodes.get(&n)
    }
    pub fn segment(&self, s: SegmentId) -> Option<&Segment> {
        self.segments.get(&s)
    }
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values()
    }
    pub fn segments(&self) -> impl Iterator<Item = &Segment> {
        self.segments.values()
    }
    /// ノードにつながる線路（ID 順）。
    pub fn segments_at(&self, n: NodeId) -> Vec<SegmentId> {
        self.incident
            .get(&n)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// `t` の終端のノードから、続けて進める線路と向き（ID 順）。
    pub fn next(&self, t: Travel) -> Vec<Travel> {
        let Some(seg) = self.segments.get(&t.seg) else {
            return vec![];
        };
        let at = seg.exit(t.dir);
        let Some(node) = self.nodes.get(&at) else {
            return vec![];
        };
        let others: Vec<SegmentId> = match &node.kind {
            NodeKind::BufferStop => vec![],
            NodeKind::Plain => self.segments_at(at).into_iter().filter(|s| *s != t.seg).collect(),
            NodeKind::Switch(legs) => {
                if t.seg == legs.toe {
                    legs.branches.clone()
                } else if legs.branches.contains(&t.seg) {
                    vec![legs.toe]
                } else {
                    vec![]
                }
            }
            NodeKind::Crossing(legs) => legs.partner(t.seg).into_iter().collect(),
        };
        let mut out = Vec::new();
        for s in others {
            if let Some(next_seg) = self.segments.get(&s) {
                // 両端が同じノード（自己ループ）でも、入った端の反対側へ進む
                if let Some(d) = next_seg.dir_from(at) {
                    out.push(Travel { seg: s, dir: d });
                }
            }
        }
        out
    }

    /// 車両 `v` が進入できる線路だけに絞った [`Self::next`]（T-115）。
    pub fn next_for(&self, t: Travel, v: &VehicleCompat) -> Vec<Travel> {
        self.next(t)
            .into_iter()
            .filter(|n| self.segments.get(&n.seg).is_some_and(|s| s.attrs.admits(v)))
            .collect()
    }

    fn admits(&self, s: SegmentId, v: Option<&VehicleCompat>) -> bool {
        match (self.segments.get(&s), v) {
            (Some(seg), Some(v)) => seg.attrs.admits(v),
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    fn step(&self, t: Travel, v: Option<&VehicleCompat>) -> Vec<Travel> {
        match v {
            Some(v) => self.next_for(t, v),
            None => self.next(t),
        }
    }

    /// `start` から（向きを変えずに）たどり着ける状態の集合。`start` 自身を含む。
    pub fn reachable(&self, start: Travel) -> BTreeSet<Travel> {
        self.reachable_impl(start, None)
    }

    /// 車両 `v` が進入できる線路だけを通って、たどり着ける状態の集合（T-115）。
    /// `start` 自体に進入できなければ空。
    pub fn reachable_for(&self, start: Travel, v: &VehicleCompat) -> BTreeSet<Travel> {
        self.reachable_impl(start, Some(v))
    }

    fn reachable_impl(&self, start: Travel, v: Option<&VehicleCompat>) -> BTreeSet<Travel> {
        let mut seen = BTreeSet::new();
        let mut q = VecDeque::new();
        if self.admits(start.seg, v) {
            seen.insert(start);
            q.push_back(start);
        }
        while let Some(t) = q.pop_front() {
            for n in self.step(t, v) {
                if seen.insert(n) {
                    q.push_back(n);
                }
            }
        }
        seen
    }

    /// `from` から `to` の線路まで（どちらの向きでも）行けるか。
    pub fn can_reach(&self, from: Travel, to: SegmentId) -> bool {
        self.reachable(from).iter().any(|t| t.seg == to)
    }

    /// `from` から `to` の線路までの最短（線路の本数が最少）の経路。見つからなければ None。
    pub fn route(&self, from: Travel, to: SegmentId) -> Option<Vec<Travel>> {
        self.route_impl(from, to, None)
    }

    /// 車両 `v` が進入できる線路だけを通る最短経路（T-115）。軌間・電化方式・デッドセクションが
    /// 合わない線路は除外する。
    pub fn route_for(&self, from: Travel, to: SegmentId, v: &VehicleCompat) -> Option<Vec<Travel>> {
        self.route_impl(from, to, Some(v))
    }

    fn route_impl(&self, from: Travel, to: SegmentId, v: Option<&VehicleCompat>) -> Option<Vec<Travel>> {
        if !self.admits(from.seg, v) {
            return None;
        }
        let mut prev: BTreeMap<Travel, Option<Travel>> = BTreeMap::new();
        let mut q = VecDeque::new();
        prev.insert(from, None);
        q.push_back(from);
        while let Some(t) = q.pop_front() {
            if t.seg == to {
                let mut path = vec![t];
                let mut cur = t;
                while let Some(Some(p)) = prev.get(&cur) {
                    path.push(*p);
                    cur = *p;
                }
                path.reverse();
                return Some(path);
            }
            for n in self.step(t, v) {
                if let std::collections::btree_map::Entry::Vacant(e) = prev.entry(n) {
                    e.insert(Some(t));
                    q.push_back(n);
                }
            }
        }
        None
    }
}

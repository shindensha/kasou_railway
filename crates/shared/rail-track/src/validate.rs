//! グラフ検証（03章 §3.1）。孤立端点・分岐器の脚の欠落・自己ループ・重複セグメントなどを見つける。

use crate::graph::{NodeKind, TrackGraph};
use crate::{NodeId, SegmentId};
use rail_core::{DomainError, ErrorCode};
use serde::Serialize;
use std::collections::BTreeMap;

/// 重複とみなす実長の差 [m]
const DUPLICATE_TOLERANCE_M: f64 = 0.01;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum IssueKind {
    /// 車止めでない行き止まり
    IsolatedEnd,
    /// どの線路ともつながっていない点
    OrphanNode,
    /// 普通の接続点に3本以上つながっている（分岐器にすべき）
    JunctionWithoutSwitch,
    /// 分岐器の脚の設定と、実際につながっている線路が合わない
    SwitchLegMismatch,
    /// 車止めに2本以上つながっている
    BufferStopNotEnd,
    /// 両端が同じ点の線路
    SelfLoop,
    /// 同じ2点を結ぶ、同じ形の線路が重なっている
    DuplicateSegment,
}

/// 検証で見つかった問題。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub kind: IssueKind,
    pub nodes: Vec<NodeId>,
    pub segments: Vec<SegmentId>,
}

impl Issue {
    pub fn code(&self) -> ErrorCode {
        let n = match self.kind {
            IssueKind::IsolatedEnd => 101,
            IssueKind::OrphanNode => 102,
            IssueKind::JunctionWithoutSwitch => 103,
            IssueKind::SwitchLegMismatch => 104,
            IssueKind::BufferStopNotEnd => 105,
            IssueKind::SelfLoop => 106,
            IssueKind::DuplicateSegment => 107,
        };
        ErrorCode::new("TRK", n)
    }

    pub fn message_ja(&self) -> &'static str {
        match self.kind {
            IssueKind::IsolatedEnd => {
                "線路の端が行き止まりです（車止めを置くか、他の線路につないでください）"
            }
            IssueKind::OrphanNode => "どの線路ともつながっていない点があります",
            IssueKind::JunctionWithoutSwitch => "3本以上の線路が分岐器なしでつながっています",
            IssueKind::SwitchLegMismatch => {
                "分岐器の脚（先端・定位・反位）の設定が、つながっている線路と合いません"
            }
            IssueKind::BufferStopNotEnd => "車止めに2本以上の線路がつながっています",
            IssueKind::SelfLoop => "両端が同じ点の線路があります",
            IssueKind::DuplicateSegment => "同じ2点を結ぶ線路が重なっています",
        }
    }

    pub fn to_domain(&self) -> DomainError {
        let mut e = DomainError::new(self.code(), self.message_ja());
        for n in &self.nodes {
            e = e.with_entity(n);
        }
        for s in &self.segments {
            e = e.with_entity(s);
        }
        e
    }
}

impl TrackGraph {
    /// 線路網を検証し、問題を決まった順（種類→ID）で返す。
    pub fn validate(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        for node in self.nodes() {
            let segs = self.segments_at(node.id);
            match &node.kind {
                NodeKind::Plain => match segs.len() {
                    0 => out.push(issue(IssueKind::OrphanNode, vec![node.id], vec![])),
                    1 => out.push(issue(IssueKind::IsolatedEnd, vec![node.id], segs)),
                    2 => {}
                    _ => out.push(issue(IssueKind::JunctionWithoutSwitch, vec![node.id], segs)),
                },
                NodeKind::BufferStop => match segs.len() {
                    0 => out.push(issue(IssueKind::OrphanNode, vec![node.id], vec![])),
                    1 => {}
                    _ => out.push(issue(IssueKind::BufferStopNotEnd, vec![node.id], segs)),
                },
                NodeKind::Switch(legs) => {
                    let mut declared: Vec<SegmentId> = std::iter::once(legs.toe)
                        .chain(legs.branches.iter().copied())
                        .collect();
                    declared.sort();
                    let dup = declared.windows(2).any(|w| w[0] == w[1]);
                    if legs.branches.len() < 2 || dup || declared != segs {
                        out.push(issue(IssueKind::SwitchLegMismatch, vec![node.id], segs));
                    }
                }
            }
        }
        // 重複：同じ2点を結び、形も同じ線路。行き違い設備（本線と副本線）やループ線のように
        // 同じ2点を別の経路で結ぶのは正常なので、形で区別する。平面線形（T-105）ができるまでは実長で近似する。
        let mut pairs: BTreeMap<(NodeId, NodeId), Vec<(SegmentId, f64)>> = BTreeMap::new();
        for s in self.segments() {
            if s.a == s.b {
                out.push(issue(IssueKind::SelfLoop, vec![s.a], vec![s.id]));
            }
            let key = if s.a <= s.b { (s.a, s.b) } else { (s.b, s.a) };
            pairs.entry(key).or_default().push((s.id, s.length_m));
        }
        for ((a, b), segs) in pairs {
            for (i, (s1, l1)) in segs.iter().enumerate() {
                for (s2, l2) in segs.iter().skip(i + 1) {
                    if (l1 - l2).abs() < DUPLICATE_TOLERANCE_M {
                        out.push(issue(IssueKind::DuplicateSegment, vec![a, b], vec![*s1, *s2]));
                    }
                }
            }
        }
        out.sort_by(|x, y| (&x.kind, &x.nodes, &x.segments).cmp(&(&y.kind, &y.nodes, &y.segments)));
        out
    }
}

fn issue(kind: IssueKind, nodes: Vec<NodeId>, segments: Vec<SegmentId>) -> Issue {
    Issue {
        kind,
        nodes,
        segments,
    }
}

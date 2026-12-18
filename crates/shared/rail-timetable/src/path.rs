//! 列車の経路探索（DES-06 §1.1 手順3、T-401）。
//!
//! 線路グラフの「線路と向き」（[`Travel`]）を状態にしたダイクストラ法。コストは走行時分の推定値
//! （線路長 ÷ 速度）に、分岐器の反位側を通るときの罰則を加えたもの。経由点を順に満たし、
//! 列車（編成）が入れない線路（軌間・電化・デッドセクション・限界・軸重が合わない）は除く。
//! 経由点で折り返す（向きを変える）こともできる。
//!
//! trace: T-401

use rail_track::{Dir, Incompat, NodeKind, SegmentId, TrackGraph, Travel, VehicleCompat};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

/// 経由点。`dir` が None ならどちらの向きで通ってもよい。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Via {
    pub seg: SegmentId,
    #[serde(default)]
    pub dir: Option<Dir>,
    /// ここで折り返す（次の区間は逆向きに出発する）
    #[serde(default)]
    pub reverse: bool,
}

impl Via {
    pub fn seg(seg: SegmentId) -> Self {
        Self {
            seg,
            dir: None,
            reverse: false,
        }
    }
    pub fn dir(seg: SegmentId, dir: Dir) -> Self {
        Self {
            seg,
            dir: Some(dir),
            reverse: false,
        }
    }
}

/// 経路探索の設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathOptions {
    /// 線路に最高速度がないときに使う速度 [km/h]
    pub default_speed_kmh: f64,
    /// 分岐器の反位側（`branches[1]` 以降）を通るときの罰則 [s]
    pub diverging_penalty_s: f64,
    /// 列車の編成の適合条件。None なら線路の属性で除外しない
    pub vehicle: Option<VehicleCompat>,
}

impl Default for PathOptions {
    fn default() -> Self {
        Self {
            default_speed_kmh: 100.0,
            diverging_penalty_s: 20.0,
            vehicle: None,
        }
    }
}

/// 探索の結果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedPath {
    /// 通る線路と向き（先頭は最初の経由点）。折返しでは同じ線路が逆向きで続く
    pub travels: Vec<Travel>,
    /// 各経由点が `travels` の何番目か
    pub via_index: Vec<usize>,
    /// 合計の長さ [m]（折返しで重なる線路は両方数える）
    pub length_m: f64,
    /// 推定の走行時分 [s]（罰則を含む）
    pub cost_s: f64,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
pub enum PathError {
    #[error("経由点がありません")]
    Empty,
    #[error("線路 {0} がありません")]
    NoSegment(SegmentId),
    #[error("経由点 {index} の線路に入れません：{}", reason.message_ja())]
    Incompatible {
        index: usize,
        seg: SegmentId,
        reason: Incompat,
    },
    #[error("経由点 {from} から {to} へ行く経路がありません")]
    Unreachable { from: usize, to: usize },
}

#[derive(PartialEq)]
struct Item {
    cost: f64,
    t: Travel,
}
impl Eq for Item {}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> Ordering {
        // 小さいコストを先に。同じなら Travel の順（決定論）
        o.cost.total_cmp(&self.cost).then_with(|| o.t.cmp(&self.t))
    }
}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

fn seg_cost(g: &TrackGraph, s: SegmentId, o: &PathOptions) -> f64 {
    g.segment(s).map_or(f64::INFINITY, |seg| {
        let raw_v = seg
            .attrs
            .max_speed_kmh
            .map(f64::from)
            .unwrap_or(o.default_speed_kmh);
        let v = if raw_v.is_finite() { raw_v.max(1.0) } else { 1.0 };
        seg.length_m.max(0.0) / (v / 3.6)
    })
}

/// `from` から `to` に入るとき、分岐器の反位側を通るか。
fn diverging(g: &TrackGraph, from: Travel, to: Travel) -> bool {
    let Some(seg) = g.segment(from.seg) else {
        return false;
    };
    let Some(node) = g.node(seg.exit(from.dir)) else {
        return false;
    };
    match &node.kind {
        NodeKind::Switch(legs) => {
            let normal = legs.branches.first().copied();
            (from.seg == legs.toe && Some(to.seg) != normal)
                || (to.seg == legs.toe && Some(from.seg) != normal)
        }
        _ => false,
    }
}

fn step(g: &TrackGraph, t: Travel, o: &PathOptions) -> Vec<Travel> {
    match &o.vehicle {
        Some(v) => g.next_for(t, v),
        None => g.next(t),
    }
}

/// 1区間のダイクストラ。`from` から、`target` を満たす状態まで。経路（`from` を含む）とコスト。
fn leg(g: &TrackGraph, from: Travel, target: &Via, o: &PathOptions) -> Option<(Vec<Travel>, f64)> {
    let hit = |t: Travel| t.seg == target.seg && target.dir.is_none_or(|d| d == t.dir);
    if hit(from) {
        return Some((vec![from], 0.0));
    }
    let mut dist: BTreeMap<Travel, f64> = BTreeMap::new();
    let mut prev: BTreeMap<Travel, Travel> = BTreeMap::new();
    let mut heap = BinaryHeap::new();
    dist.insert(from, 0.0);
    heap.push(Item { cost: 0.0, t: from });
    while let Some(Item { cost, t }) = heap.pop() {
        if dist.get(&t).is_some_and(|d| cost > *d) {
            continue;
        }
        if hit(t) {
            let mut path = vec![t];
            let mut cur = t;
            while let Some(p) = prev.get(&cur) {
                path.push(*p);
                cur = *p;
            }
            path.reverse();
            return Some((path, cost));
        }
        for n in step(g, t, o) {
            let p = o.diverging_penalty_s;
            let pen = if p.is_finite() { p.max(0.0) } else { 0.0 };
            let c = cost + seg_cost(g, n.seg, o) + if diverging(g, t, n) { pen } else { 0.0 };
            if dist.get(&n).is_none_or(|d| c < *d) {
                dist.insert(n, c);
                prev.insert(n, t);
                heap.push(Item { cost: c, t: n });
            }
        }
    }
    None
}

fn check_via(g: &TrackGraph, i: usize, v: &Via, o: &PathOptions) -> Result<(), PathError> {
    let seg = g.segment(v.seg).ok_or(PathError::NoSegment(v.seg))?;
    if let Some(vc) = &o.vehicle {
        seg.attrs.check(vc).map_err(|reason| PathError::Incompatible {
            index: i,
            seg: v.seg,
            reason,
        })?;
    }
    Ok(())
}

fn chain(g: &TrackGraph, start: Travel, vias: &[Via], o: &PathOptions) -> Result<ResolvedPath, PathError> {
    let mut travels = vec![start];
    let mut via_index = vec![0];
    let mut cost = seg_cost(g, start.seg, o);
    let mut cur = start;
    for (i, v) in vias.iter().enumerate().skip(1) {
        if vias[i - 1].reverse {
            cur = Travel {
                seg: cur.seg,
                dir: cur.dir.reversed(),
            };
            travels.push(cur);
            cost += seg_cost(g, cur.seg, o);
        }
        let (p, c) = leg(g, cur, v, o).ok_or(PathError::Unreachable { from: i - 1, to: i })?;
        travels.extend(p.iter().skip(1).copied());
        cost += c;
        cur = *p.last().unwrap_or(&cur);
        via_index.push(travels.len() - 1);
    }
    let length_m = travels
        .iter()
        .filter_map(|t| g.segment(t.seg))
        .map(|s| s.length_m)
        .sum();
    Ok(ResolvedPath {
        travels,
        via_index,
        length_m,
        cost_s: cost,
    })
}

/// 経由点（始発・途中・終着の線路）を順に通る経路を探す。
///
/// 最初の経由点の向きが決まっていなければ、両方の向きで探して推定時分の小さい方を採る。
pub fn find_path(g: &TrackGraph, vias: &[Via], o: &PathOptions) -> Result<ResolvedPath, PathError> {
    let first = vias.first().ok_or(PathError::Empty)?;
    for (i, v) in vias.iter().enumerate() {
        check_via(g, i, v, o)?;
    }
    let dirs: Vec<Dir> = match first.dir {
        Some(d) => vec![d],
        None => vec![Dir::AtoB, Dir::BtoA],
    };
    let mut best: Option<ResolvedPath> = None;
    let mut last_err = PathError::Empty;
    for d in dirs {
        match chain(
            g,
            Travel {
                seg: first.seg,
                dir: d,
            },
            vias,
            o,
        ) {
            Ok(p) => {
                if best.as_ref().is_none_or(|b| p.cost_s < b.cost_s - 1e-9) {
                    best = Some(p);
                }
            }
            Err(e) => {
                let keep = match (&last_err, &e) {
                    (PathError::Unreachable { from: f1, .. }, PathError::Unreachable { from: f2, .. }) => {
                        f2 > f1
                    }
                    _ => true,
                };
                if keep {
                    last_err = e;
                }
            }
        }
    }
    best.ok_or(last_err)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;
    use rail_core::geo::LonLat;
    use rail_track::{Electrification, SwitchLegs, TrackAttrs};

    /// A ─s1─ X ─s2(定位・直線 1000m)─ Y ─s4─ B
    ///             └s3(反位 600m・非電化)─┘
    pub fn loop_graph() -> (TrackGraph, [SegmentId; 4]) {
        let mut g = TrackGraph::new();
        let p = LonLat { lon: 0.0, lat: 0.0 };
        let a = g.add_node(p, NodeKind::BufferStop);
        let x = g.add_node(p, NodeKind::Plain);
        let y = g.add_node(p, NodeKind::Plain);
        let b = g.add_node(p, NodeKind::BufferStop);
        let s1 = g.add_segment(a, x, 500.0).unwrap();
        let s2 = g.add_segment(x, y, 1000.0).unwrap();
        let s3 = g.add_segment(x, y, 600.0).unwrap();
        let s4 = g.add_segment(y, b, 500.0).unwrap();
        g.set_kind(
            x,
            NodeKind::Switch(SwitchLegs {
                toe: s1,
                branches: vec![s2, s3],
            }),
        )
        .unwrap();
        g.set_kind(
            y,
            NodeKind::Switch(SwitchLegs {
                toe: s4,
                branches: vec![s2, s3],
            }),
        )
        .unwrap();
        let attrs = TrackAttrs {
            electrification: Electrification::None,
            ..TrackAttrs::default()
        };
        g.set_attrs(s3, attrs).unwrap();
        (g, [s1, s2, s3, s4])
    }

    #[test]
    fn shortest_with_penalty_and_via() {
        let (g, [s1, s2, s3, s4]) = loop_graph();
        // 罰則なし：短い反位側（600m）を通る
        let o = PathOptions {
            diverging_penalty_s: 0.0,
            ..PathOptions::default()
        };
        let p = find_path(&g, &[Via::seg(s1), Via::seg(s4)], &o).unwrap();
        assert_eq!(
            p.travels.iter().map(|t| t.seg).collect::<Vec<_>>(),
            vec![s1, s3, s4]
        );
        assert!((p.length_m - 1600.0).abs() < 1e-9);
        // 罰則 20s×2：直線（定位）側の方が速い
        let p = find_path(&g, &[Via::seg(s1), Via::seg(s4)], &PathOptions::default()).unwrap();
        assert_eq!(
            p.travels.iter().map(|t| t.seg).collect::<Vec<_>>(),
            vec![s1, s2, s4]
        );
        // 経由指定：s3 を通る
        let p = find_path(
            &g,
            &[Via::seg(s1), Via::seg(s3), Via::seg(s4)],
            &PathOptions::default(),
        )
        .unwrap();
        assert_eq!(
            p.travels.iter().map(|t| t.seg).collect::<Vec<_>>(),
            vec![s1, s3, s4]
        );
        assert_eq!(p.via_index, vec![0, 1, 2]);
    }

    #[test]
    fn excludes_incompatible_track() {
        let (g, [s1, s2, s3, s4]) = loop_graph();
        let electric = PathOptions {
            diverging_penalty_s: 0.0,
            vehicle: Some(VehicleCompat::dc_electric_narrow()),
            ..PathOptions::default()
        };
        // 電車は非電化の s3 を避けて s2 を通る
        let p = find_path(&g, &[Via::seg(s1), Via::seg(s4)], &electric).unwrap();
        assert_eq!(
            p.travels.iter().map(|t| t.seg).collect::<Vec<_>>(),
            vec![s1, s2, s4]
        );
        // s3 経由の指定は入れない
        let e = find_path(&g, &[Via::seg(s1), Via::seg(s3), Via::seg(s4)], &electric).unwrap_err();
        assert!(
            matches!(
                e,
                PathError::Incompatible {
                    index: 1,
                    reason: Incompat::Power,
                    ..
                }
            ),
            "{e:?}"
        );
        // 軌間が合わない
        let mut std_g = VehicleCompat::diesel_narrow();
        std_g.gauges = rail_track::GaugeSet::STANDARD;
        let o = PathOptions {
            vehicle: Some(std_g),
            ..PathOptions::default()
        };
        let e = find_path(&g, &[Via::seg(s1), Via::seg(s4)], &o).unwrap_err();
        assert!(matches!(
            e,
            PathError::Incompatible {
                index: 0,
                reason: Incompat::Gauge,
                ..
            }
        ));
    }

    #[test]
    fn reverse_and_unreachable() {
        let (g, [s1, s2, _s3, s4]) = loop_graph();
        // B 方向へ出て s2 で折り返し、A へ戻る
        let mut v = Via::seg(s2);
        v.reverse = true;
        let p = find_path(
            &g,
            &[Via::dir(s1, Dir::AtoB), v, Via::seg(s1)],
            &PathOptions::default(),
        )
        .unwrap();
        let segs: Vec<_> = p.travels.iter().map(|t| t.seg).collect();
        assert_eq!(segs.first(), Some(&s1));
        assert_eq!(segs.last(), Some(&s1));
        assert!(segs.contains(&s2));
        // 折返しなしで同じ線路を逆向きに通ることはできない（車止めの先）
        let e = find_path(
            &g,
            &[Via::dir(s4, Dir::AtoB), Via::seg(s1)],
            &PathOptions::default(),
        )
        .unwrap_err();
        assert_eq!(e, PathError::Unreachable { from: 0, to: 1 });
        assert_eq!(
            find_path(&g, &[], &PathOptions::default()).unwrap_err(),
            PathError::Empty
        );
    }
}

//! 進路の自動生成と競合表（04章 §6、SIG-004・STN-011、T-209）。
//!
//! 進路は信号機から毎回求める（保存しない）。
//!
//! - 始端：主信号（場内・出発・閉塞）なら列車進路、入換信号なら入換進路
//! - 前方へたどり、次の同じ向きの停止信号（列車進路は主信号、入換進路は入換信号も）か車止めまで。
//!   対向の分岐器（先端から入る）では定位・反位の両方を、背向の分岐器（分岐側から入る）では来た脚の向きを要る
//! - 過走余裕：列車進路の終端信号の先 [`OVERLAP_M`]。対向の分岐器は定位、背向は来た脚の向き。車止めまでで
//!   足りなければ「過走余裕が短い」（警戒の現示に使う）
//! - 側面防護：通る分岐器の使わない分岐側の脚が短い（[`FLANK_MAX_M`] 以下、渡り線など）とき、その先の分岐器を、
//!   その脚へ開かない向きに固定する（横から脚に入った車両が、通る分岐器を割り出して進路に入らないように）。
//!   長い番線は出発信号が守るので固定しない（同時にできる到着と出発を妨げない）。始端信号の後ろ・終端信号の先は
//!   軌道回路の予約（共有の競合）で守るので、側面防護にしない（続けて設定する進路が行き詰まらないように）
//!
//! 競合：通る軌道回路の共有（過走余裕を含む。続けて設定する進路は除く）、分岐器の向きの矛盾、
//! 側面防護の矛盾、同じ線路の逆向き。
//!
//! trace: T-209

use crate::model::{Loc, Signal, SignalKind};
use crate::tvd::TvdMap;
use rail_track::{Dir, NodeId, NodeKind, SegmentId, TrackGraph, Travel};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// 列車進路の過走余裕 [m]
pub const OVERLAP_M: f64 = 100.0;
/// 側面防護で固定する、使わない脚の最大の長さ [m]
pub const FLANK_MAX_M: f64 = 200.0;
/// 進路の最大の長さ [m]（信号のない長い線路を進路にしない）
pub const MAX_ROUTE_M: f64 = 20_000.0;

/// 信号機の識別子（呼び出し側の ID）
pub type SignalRef = i64;

/// 分岐器の向き：定位は分岐側の1本目、反位は2本目の脚。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchPos {
    Normal,
    Reverse,
}

impl SwitchPos {
    pub fn of_branch(k: usize) -> Self {
        if k == 0 {
            SwitchPos::Normal
        } else {
            SwitchPos::Reverse
        }
    }
    pub fn branch(self) -> usize {
        match self {
            SwitchPos::Normal => 0,
            SwitchPos::Reverse => 1,
        }
    }
    pub fn other(self) -> Self {
        match self {
            SwitchPos::Normal => SwitchPos::Reverse,
            SwitchPos::Reverse => SwitchPos::Normal,
        }
    }
    pub fn label_ja(self) -> &'static str {
        match self {
            SwitchPos::Normal => "定位",
            SwitchPos::Reverse => "反位",
        }
    }
}

/// 線路の一部を一方向に通る [from_m, to_m]（a 端からの距離、from ≤ to）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Span {
    pub seg: SegmentId,
    pub dir: Dir,
    pub from_m: f64,
    pub to_m: f64,
}

impl Span {
    pub fn len(&self) -> f64 {
        self.to_m - self.from_m
    }
    pub fn is_empty(&self) -> bool {
        self.len() <= 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    /// 列車進路
    Main,
    /// 入換進路
    Shunt,
}

/// 進路。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Route {
    pub entry: SignalRef,
    /// 終端信号（None なら車止めまで）
    pub exit: Option<SignalRef>,
    pub kind: RouteKind,
    pub path: Vec<Span>,
    pub length_m: f64,
    /// 通る軌道回路（順に）
    pub tvds: Vec<usize>,
    /// 接近区間（始端信号の手前の軌道回路）
    pub approach_tvd: Option<usize>,
    /// 要る分岐器の向き（通る順）
    pub points: Vec<(NodeId, SwitchPos)>,
    /// 側面防護で固定する分岐器
    pub flank: Vec<(NodeId, SwitchPos)>,
    pub overlap: Vec<Span>,
    pub overlap_tvds: Vec<usize>,
    pub overlap_points: Vec<(NodeId, SwitchPos)>,
    /// 過走余裕が [`OVERLAP_M`] に足りない（車止めまで）
    pub short_overlap: bool,
    /// 進路の制限速度 [km/h]（反位で通る分岐器の制限と線路の最高速度の最小）
    pub speed_kmh: f64,
}

impl Route {
    /// 進路が押さえる軌道回路（通る＋過走余裕）
    pub fn all_tvds(&self) -> impl Iterator<Item = usize> + '_ {
        self.tvds.iter().chain(&self.overlap_tvds).copied()
    }
    /// 進路が鎖錠する分岐器の向き（通る＋過走余裕＋側面防護）
    pub fn all_points(&self) -> impl Iterator<Item = (NodeId, SwitchPos)> + '_ {
        self.points
            .iter()
            .chain(&self.overlap_points)
            .chain(&self.flank)
            .copied()
    }
    /// 反位で通る分岐器があるか
    pub fn diverging(&self) -> bool {
        self.points.iter().any(|(_, p)| *p == SwitchPos::Reverse)
    }
}

/// 進路の生成の入力。
pub struct RouteInput<'a> {
    pub graph: &'a TrackGraph,
    pub tvds: &'a TvdMap,
    /// 生きている信号機
    pub signals: &'a [(SignalRef, Signal)],
    /// 分岐器の反位側の制限速度 [km/h]
    pub diverge_kmh: &'a dyn Fn(NodeId) -> f64,
    pub line_speed_kmh: &'a dyn Fn(SegmentId) -> f64,
}

fn start_of(g: &TrackGraph, t: Travel) -> f64 {
    match t.dir {
        Dir::AtoB => 0.0,
        Dir::BtoA => g.segment(t.seg).map(|s| s.length_m).unwrap_or(0.0),
    }
}

/// 節点を越えた次の線路（分岐器では向きも返す）。`want` は対向の分岐器で選ぶ脚（None なら全部）。
fn next_travels(
    g: &TrackGraph,
    t: Travel,
    want: Option<SwitchPos>,
) -> Vec<(Travel, Option<(NodeId, SwitchPos)>)> {
    let Some(seg) = g.segment(t.seg) else {
        return vec![];
    };
    let n = seg.exit(t.dir);
    let Some(node) = g.node(n) else { return vec![] };
    let mk = |s: SegmentId| {
        g.segment(s)
            .and_then(|x| x.dir_from(n))
            .map(|d| Travel { seg: s, dir: d })
    };
    match &node.kind {
        NodeKind::Plain => g
            .segments_at(n)
            .into_iter()
            .filter(|s| *s != t.seg)
            .filter_map(|s| mk(s).map(|tr| (tr, None)))
            .collect(),
        NodeKind::Switch(legs) if legs.toe == t.seg => legs
            .branches
            .iter()
            .take(2)
            .enumerate()
            .filter(|(k, _)| want.is_none_or(|w| w.branch() == *k))
            .filter_map(|(k, b)| mk(*b).map(|tr| (tr, Some((n, SwitchPos::of_branch(k))))))
            .collect(),
        NodeKind::Switch(legs) => match legs.branches.iter().take(2).position(|b| *b == t.seg) {
            Some(k) => mk(legs.toe)
                .map(|tr| vec![(tr, Some((n, SwitchPos::of_branch(k))))])
                .unwrap_or_default(),
            None => vec![],
        },
        NodeKind::Crossing(legs) => legs
            .partner(t.seg)
            .and_then(mk)
            .map(|tr| vec![(tr, None)])
            .unwrap_or_default(),
        NodeKind::BufferStop => vec![],
    }
}

/// 線路を一方向に通る部分の軌道回路（通る順、続けて同じものは1つ）。
fn tvds_of(map: &TvdMap, spans: &[Span]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for sp in spans {
        let mut ps: Vec<(f64, f64, usize)> = map
            .pieces_of(sp.seg)
            .iter()
            .filter(|(f, t, _)| t.min(sp.to_m) - f.max(sp.from_m) > 1e-6)
            .copied()
            .collect();
        if sp.dir == Dir::BtoA {
            ps.reverse();
        }
        for (_, _, k) in ps {
            if out.last() != Some(&k) {
                out.push(k);
            }
        }
    }
    out
}

/// 信号機ごとの位置（線路 → (位置, 向き, 信号, 種別)）
type SigIndex = BTreeMap<SegmentId, Vec<(f64, Dir, SignalRef, SignalKind)>>;

struct Gen<'a, 'b> {
    inp: &'b RouteInput<'a>,
    sigs: SigIndex,
    out: Vec<Route>,
}

impl Gen<'_, '_> {
    /// 進む向きで `from` より先にある、止まる信号のうち最も近いもの。始端の線路では始端信号を除くため
    /// 0.5 m より先、次の線路からは線路の端ちょうども含む
    fn signal_ahead(&self, t: Travel, from: f64, kind: SignalKind, first: bool) -> Option<(f64, SignalRef)> {
        let gap = if first { 0.5 } else { -1e-9 };
        let list = self.sigs.get(&t.seg)?;
        let stops = |k: SignalKind| match kind {
            SignalKind::Shunt => k.is_stop(),
            _ => k.is_main(),
        };
        let ahead = list
            .iter()
            .filter(|(_, d, _, k)| *d == t.dir && stops(*k))
            .filter(|(x, _, _, _)| match t.dir {
                Dir::AtoB => *x > from + gap,
                Dir::BtoA => *x < from - gap,
            });
        match t.dir {
            Dir::AtoB => ahead.min_by(|a, b| a.0.total_cmp(&b.0)),
            Dir::BtoA => ahead.max_by(|a, b| a.0.total_cmp(&b.0)),
        }
        .map(|x| (x.0, x.2))
    }

    fn span(&self, t: Travel, from: f64, to: f64) -> Span {
        Span {
            seg: t.seg,
            dir: t.dir,
            from_m: from.min(to),
            to_m: from.max(to),
        }
    }

    #[allow(clippy::too_many_arguments)] // 深さ優先の状態（経路・分岐器・長さ）をそのまま渡す
    fn dfs(
        &mut self,
        entry: (SignalRef, Loc, Dir, SignalKind),
        t: Travel,
        from: f64,
        path: &mut Vec<Span>,
        points: &mut Vec<(NodeId, SwitchPos)>,
        len: f64,
    ) {
        let g = self.inp.graph;
        let Some(seg) = g.segment(t.seg) else { return };
        let end = match t.dir {
            Dir::AtoB => seg.length_m,
            Dir::BtoA => 0.0,
        };
        if let Some((x, sig)) = self.signal_ahead(t, from, entry.3, path.is_empty()) {
            path.push(self.span(t, from, x));
            self.emit(
                entry,
                path,
                points,
                Some((sig, Loc { seg: t.seg, at_m: x }, t.dir)),
            );
            path.pop();
            return;
        }
        let here = (end - from).abs();
        if len + here > MAX_ROUTE_M {
            return;
        }
        path.push(self.span(t, from, end));
        let nexts = next_travels(g, t, None);
        if nexts.is_empty() {
            // 車止め（または行き止まり）
            if matches!(
                g.node(seg.exit(t.dir)).map(|n| &n.kind),
                Some(NodeKind::BufferStop)
            ) {
                self.emit(entry, path, points, None);
            }
        }
        for (nt, pt) in nexts {
            // 同じ線路を同じ進路で二度通らない
            if path.iter().any(|s| s.seg == nt.seg) {
                continue;
            }
            if let Some(p) = pt {
                points.push(p);
            }
            let f = start_of(g, nt);
            self.dfs(entry, nt, f, path, points, len + here);
            if pt.is_some() {
                points.pop();
            }
        }
        path.pop();
    }

    /// 過走余裕：終端信号の先 OVERLAP_M（対向の分岐器は定位）。
    fn overlap(&self, at: Loc, dir: Dir) -> (Vec<Span>, Vec<(NodeId, SwitchPos)>, bool) {
        let g = self.inp.graph;
        let mut spans = Vec::new();
        let mut pts = Vec::new();
        let mut t = Travel { seg: at.seg, dir };
        let mut from = at.at_m;
        let mut left = OVERLAP_M;
        for _ in 0..64 {
            let Some(seg) = g.segment(t.seg) else { break };
            let end = match t.dir {
                Dir::AtoB => seg.length_m,
                Dir::BtoA => 0.0,
            };
            let here = (end - from).abs();
            if here >= left {
                let to = match t.dir {
                    Dir::AtoB => from + left,
                    Dir::BtoA => from - left,
                };
                spans.push(self.span(t, from, to));
                return (spans, pts, false);
            }
            if here > 1e-9 {
                spans.push(self.span(t, from, end));
            }
            left -= here;
            let nexts = next_travels(g, t, Some(SwitchPos::Normal));
            let Some((nt, pt)) = nexts.into_iter().next() else {
                // 車止め：過走余裕が短い
                return (spans, pts, true);
            };
            if let Some(p) = pt {
                pts.push(p);
            }
            from = start_of(g, nt);
            t = nt;
        }
        (spans, pts, false)
    }

    /// 側面防護
    fn flank(&self, path: &[Span], used: &[(NodeId, SwitchPos)]) -> Vec<(NodeId, SwitchPos)> {
        let g = self.inp.graph;
        let used_nodes: BTreeSet<NodeId> = used.iter().map(|x| x.0).collect();
        let segs: BTreeSet<SegmentId> = path.iter().map(|s| s.seg).collect();
        let mut out: Vec<(NodeId, SwitchPos)> = Vec::new();
        // 通る分岐器の、使わない分岐側の脚の先の分岐器
        for (n, p) in used {
            let Some(NodeKind::Switch(legs)) = g.node(*n).map(|x| &x.kind) else {
                continue;
            };
            let Some(other) = legs.branches.get(p.other().branch()).copied() else {
                continue;
            };
            if segs.contains(&other) {
                continue;
            }
            let Some(oseg) = g.segment(other) else { continue };
            if oseg.length_m > FLANK_MAX_M {
                continue;
            }
            let far = if oseg.a == *n { oseg.b } else { oseg.a };
            if let Some(NodeKind::Switch(l2)) = g.node(far).map(|x| &x.kind) {
                if let Some(k) = l2.branches.iter().take(2).position(|b| *b == other) {
                    if !used_nodes.contains(&far) && !out.iter().any(|x| x.0 == far) {
                        out.push((far, SwitchPos::of_branch(k).other()));
                    }
                }
            }
        }
        out
    }

    fn emit(
        &mut self,
        entry: (SignalRef, Loc, Dir, SignalKind),
        path: &[Span],
        points: &[(NodeId, SwitchPos)],
        exit: Option<(SignalRef, Loc, Dir)>,
    ) {
        let g = self.inp.graph;
        let path: Vec<Span> = path.iter().copied().filter(|s| !s.is_empty()).collect();
        let kind = if entry.3 == SignalKind::Shunt {
            RouteKind::Shunt
        } else {
            RouteKind::Main
        };
        let (overlap, overlap_points, short_overlap) = match (kind, exit) {
            (RouteKind::Main, Some((_, at, d))) => self.overlap(at, d),
            _ => (vec![], vec![], false),
        };
        let mut used: Vec<(NodeId, SwitchPos)> = points.to_vec();
        used.extend(overlap_points.iter().copied());
        let mut all_spans = path.clone();
        all_spans.extend(overlap.iter().copied());
        let flank = self.flank(&all_spans, &used);
        let tvds = tvds_of(self.inp.tvds, &path);
        let overlap_tvds: Vec<usize> = tvds_of(self.inp.tvds, &overlap)
            .into_iter()
            .filter(|k| !tvds.contains(k))
            .collect();
        // 接近区間：始端信号の 1 m 手前
        let back = match entry.2 {
            Dir::AtoB => entry.1.at_m - 1.0,
            Dir::BtoA => entry.1.at_m + 1.0,
        };
        let len0 = g.segment(entry.1.seg).map(|s| s.length_m).unwrap_or(0.0);
        let approach_tvd = if (0.0..=len0).contains(&back) {
            self.inp.tvds.at(Loc {
                seg: entry.1.seg,
                at_m: back,
            })
        } else {
            // 線路の端にある信号：手前の節点の軌道回路
            g.segment(entry.1.seg).and_then(|s| {
                let n = s.exit(entry.2.reversed());
                self.inp.tvds.of_node(n).or_else(|| {
                    let other = g.segments_at(n).into_iter().find(|x| *x != entry.1.seg)?;
                    let os = g.segment(other)?;
                    let at_m = if os.a == n { 0.5 } else { os.length_m - 0.5 };
                    self.inp.tvds.at(Loc { seg: other, at_m })
                })
            })
        };
        let mut speed = path
            .iter()
            .map(|s| (self.inp.line_speed_kmh)(s.seg))
            .fold(f64::INFINITY, f64::min);
        for (n, p) in points {
            if *p == SwitchPos::Reverse {
                speed = speed.min((self.inp.diverge_kmh)(*n));
            }
        }
        self.out.push(Route {
            entry: entry.0,
            exit: exit.map(|x| x.0),
            kind,
            length_m: path.iter().map(Span::len).sum(),
            path,
            tvds,
            approach_tvd,
            points: points.to_vec(),
            flank,
            overlap,
            overlap_tvds,
            overlap_points,
            short_overlap,
            speed_kmh: if speed.is_finite() { speed } else { 0.0 },
        });
    }
}

/// すべての進路を生成する（始端信号の順、同じ始端では探索の順＝定位が先）。
pub fn routes(inp: &RouteInput<'_>) -> Vec<Route> {
    let mut sigs: SigIndex = BTreeMap::new();
    for (id, s) in inp.signals {
        if s.origin.is_live() {
            sigs.entry(s.loc.seg)
                .or_default()
                .push((s.loc.at_m, s.dir, *id, s.kind));
        }
    }
    let mut gen = Gen {
        inp,
        sigs,
        out: Vec::new(),
    };
    for (id, s) in inp.signals {
        if !s.origin.is_live() || !(s.kind.is_main() || s.kind == SignalKind::Shunt) {
            continue;
        }
        let t = Travel {
            seg: s.loc.seg,
            dir: s.dir,
        };
        let mut path = Vec::new();
        let mut points = Vec::new();
        gen.dfs(
            (*id, s.loc, s.dir, s.kind),
            t,
            s.loc.at_m,
            &mut path,
            &mut points,
            0.0,
        );
    }
    gen.out
}

/// 競合の理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// 同じ軌道回路を通る・押さえる
    SharedTvd,
    /// 同じ分岐器を違う向きで要る
    PointMismatch,
    /// 側面防護の向きと、もう一方の進路の向きが違う
    Flank,
    /// 同じ線路を逆向きに通る
    Opposing,
}

impl ConflictKind {
    pub fn label_ja(self) -> &'static str {
        match self {
            ConflictKind::SharedTvd => "軌道回路の共有",
            ConflictKind::PointMismatch => "分岐器の向き",
            ConflictKind::Flank => "側面防護",
            ConflictKind::Opposing => "対向",
        }
    }
}

/// 2つの進路の競合の理由（なければ空）。
pub fn conflict(a: &Route, b: &Route) -> Vec<ConflictKind> {
    let mut out = Vec::new();
    let pa: BTreeSet<usize> = a.tvds.iter().copied().collect();
    let pb: BTreeSet<usize> = b.tvds.iter().copied().collect();
    let oa: BTreeSet<usize> = a.overlap_tvds.iter().copied().collect();
    let ob: BTreeSet<usize> = b.overlap_tvds.iter().copied().collect();
    // 続けて設定する進路（a の終端から b が始まる）は、a の過走余裕を b が通ってよい
    let a_then_b = a.exit == Some(b.entry);
    let b_then_a = b.exit == Some(a.entry);
    let shared = !pa.is_disjoint(&pb)
        || (!oa.is_disjoint(&pb) && !a_then_b)
        || (!ob.is_disjoint(&pa) && !b_then_a)
        || !oa.is_disjoint(&ob);
    if shared {
        out.push(ConflictKind::SharedTvd);
    }
    // 分岐器の向き。続けて設定する進路では、前の進路の過走余裕の向きは比べない（列車が終端の手前に
    // 着いてから解錠する。連動の [`crate::interlock::OVERLAP_RELEASE_MS`]）
    let ov_a: &[(NodeId, SwitchPos)] = if a_then_b { &[] } else { &a.overlap_points };
    let ov_b: &[(NodeId, SwitchPos)] = if b_then_a { &[] } else { &b.overlap_points };
    let want: BTreeMap<NodeId, SwitchPos> = a.points.iter().chain(ov_a).copied().collect();
    let want_b: BTreeMap<NodeId, SwitchPos> = b.points.iter().chain(ov_b).copied().collect();
    if want_b.iter().any(|(n, p)| want.get(n).is_some_and(|q| q != p)) {
        out.push(ConflictKind::PointMismatch);
    }
    let flank = a.flank.iter().any(|(n, p)| want_b.get(n).is_some_and(|q| q != p))
        || b.flank.iter().any(|(n, p)| want.get(n).is_some_and(|q| q != p));
    if flank {
        out.push(ConflictKind::Flank);
    }
    let opposing = a.path.iter().any(|x| {
        b.path
            .iter()
            .any(|y| x.seg == y.seg && x.dir != y.dir && x.to_m.min(y.to_m) - x.from_m.max(y.from_m) > 1e-6)
    });
    if opposing {
        out.push(ConflictKind::Opposing);
    }
    out
}

/// 競合表：進路ごとに、競合する進路の番号と理由。
pub fn conflict_table(routes: &[Route]) -> Vec<Vec<(usize, Vec<ConflictKind>)>> {
    let mut table: Vec<Vec<(usize, Vec<ConflictKind>)>> = vec![Vec::new(); routes.len()];
    for i in 0..routes.len() {
        for j in (i + 1)..routes.len() {
            let c = conflict(&routes[i], &routes[j]);
            if !c.is_empty() {
                table[i].push((j, c.clone()));
                table[j].push((i, c));
            }
        }
    }
    table
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use super::*;
    use crate::testutil::{layout, two_stations, Layout};

    /// 始端・終端の信号の種別と、始端の名前で進路を探す
    pub(crate) fn find(l: &Layout, entry: &str, pred: impl Fn(&Route) -> bool) -> usize {
        let id = l.signals.iter().find(|s| s.1.name == entry).unwrap().0;
        l.routes.iter().position(|r| r.entry == id && pred(r)).unwrap()
    }

    fn kind_of(l: &Layout, id: SignalRef) -> SignalKind {
        l.signals.iter().find(|s| s.0 == id).unwrap().1.kind
    }

    #[test]
    fn routes_of_two_stations() {
        let (g, st) = two_stations();
        let l = layout(g, &st);
        let count = |k: SignalKind| l.routes.iter().filter(|r| kind_of(&l, r.entry) == k).count();
        let n_block = l.signals.iter().filter(|s| s.1.kind == SignalKind::Block).count();
        // 場内は本線（定位）と副本線（反位）の2つ、出発・閉塞は1つずつ
        assert_eq!(count(SignalKind::Home), 4 * 2);
        assert_eq!(count(SignalKind::Starting), 8);
        assert_eq!(count(SignalKind::Block), n_block);
        assert_eq!(l.routes.iter().filter(|r| r.exit.is_none()).count(), 2);
        for r in &l.routes {
            assert!(r.length_m > 0.0 && !r.tvds.is_empty() && r.approach_tvd.is_some());
            assert!(!r.tvds.contains(&r.approach_tvd.unwrap()));
            assert_eq!(r.kind, RouteKind::Main);
            // 終端信号のある列車進路には過走余裕（車止めまでなら短い）
            assert_eq!(r.overlap.is_empty(), r.exit.is_none());
            let ov: f64 = r.overlap.iter().map(Span::len).sum();
            assert!(r.exit.is_none() || r.short_overlap || (ov - OVERLAP_M).abs() < 1e-6);
        }
        // 場内 → 副本線：分岐器を反位で通り、制限 45 km/h、過走余裕は反対側の分岐器も反位
        for r in l
            .routes
            .iter()
            .filter(|r| kind_of(&l, r.entry) == SignalKind::Home)
        {
            assert_eq!(r.points.len(), 1);
            assert_eq!(kind_of(&l, r.exit.unwrap()), SignalKind::Starting);
            assert_eq!(r.overlap_points.len(), 1);
            assert_eq!(r.points[0].1, r.overlap_points[0].1);
            if r.diverging() {
                assert_eq!(r.speed_kmh, 45.0);
            } else {
                assert_eq!(r.speed_kmh, 100.0);
            }
        }
    }

    #[test]
    fn conflicts_of_passing_loop() {
        let (g, st) = two_stations();
        let l = layout(g, &st);
        // 駅 A の場内9（西から）・場内10（東から）
        let west_main = find(&l, "場内9", |r| !r.diverging());
        let west_loop = find(&l, "場内9", Route::diverging);
        let east_main = find(&l, "場内10", |r| !r.diverging());
        let east_loop = find(&l, "場内10", Route::diverging);
        let c = |a: usize, b: usize| conflict(&l.routes[a], &l.routes[b]);
        // 同じ始端の2つは分岐器の向きと軌道回路で競合
        assert_eq!(
            c(west_main, west_loop),
            vec![ConflictKind::SharedTvd, ConflictKind::PointMismatch]
        );
        // 両側から同じ番線へは対向
        assert!(c(west_main, east_main).contains(&ConflictKind::Opposing));
        // 両側から別の番線へ：過走余裕が相手の分岐器にかかり、向きも違う（1線スルーは同時進入できない。T-206 の判定と同じ）
        let x = c(west_main, east_loop);
        assert!(
            x.contains(&ConflictKind::SharedTvd) && x.contains(&ConflictKind::PointMismatch),
            "{x:?}"
        );
        // 東から本線に入り、そのまま西へ出発する進路は、続けて設定できる（競合しない）
        let dep_west_main = find(&l, "出発1", |_| true);
        assert_eq!(l.routes[east_main].exit, Some(l.routes[dep_west_main].entry));
        assert!(
            c(east_main, dep_west_main).is_empty(),
            "{:?}",
            c(east_main, dep_west_main)
        );
        // 副本線から西へ出る進路は、本線から西へ出る進路・東から本線に入る進路と競合する
        let dep_west_loop = find(&l, "出発3", |_| true);
        assert!(!c(dep_west_loop, dep_west_main).is_empty());
        assert!(!c(dep_west_loop, east_main).is_empty());
        // 側面防護：使わない脚（副本線・本線、600 m）は長いので固定しない（出発信号が守る）
        assert!(l.routes.iter().all(|r| r.flank.is_empty()));
        // 競合表は対称
        let t = conflict_table(&l.routes);
        for (i, row) in t.iter().enumerate() {
            for (j, _) in row {
                assert!(t[*j].iter().any(|(k, _)| *k == i));
            }
        }
        // 駅間の続く閉塞は競合しない、逆向きは競合する
        let b13 = find(&l, "閉塞13", |_| true);
        let b14 = find(&l, "閉塞14", |_| true);
        let b17 = find(&l, "閉塞17", |_| true);
        assert!(c(b13, b14).is_empty());
        assert!(c(b13, b17).contains(&ConflictKind::Opposing));
    }

    #[test]
    fn crossover_flank_and_shunt_route() {
        use crate::model::{Origin, Signal};
        use crate::AspectSystem;
        use rail_core::geo::LonLat;
        use rail_track::SwitchLegs;
        // 並行する2本（a・b）を渡り線 x でつなぐ。a に東向きの出発、b に東向きの入換信号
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
        let x = g.add_segment(a1, b1, 200.0).unwrap();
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
        let sig = |seg, at_m, kind| Signal {
            name: String::new(),
            loc: Loc { seg, at_m },
            dir: Dir::AtoB,
            kind,
            aspects: AspectSystem::Five,
            sight_m: None,
            origin: Origin::Pinned,
        };
        let signals = vec![
            (1, sig(ta, 400.0, SignalKind::Starting)),
            (2, sig(tb, 400.0, SignalKind::Shunt)),
        ];
        // 継目：信号機の位置と、分岐器のまわり（先端側 5 m、分岐側 55 m）。渡り線の中ほども分かれる
        let l = |seg, at_m| Loc { seg, at_m };
        let joints = [
            l(ta, 400.0),
            l(tb, 400.0),
            l(ta, 495.0),
            l(ta2, 55.0),
            l(x, 55.0),
            l(x, 145.0),
            l(tb, 445.0),
            l(tb2, 5.0),
        ];
        let tvds = TvdMap::build(&g, joints.iter());
        assert_ne!(tvds.of_node(a1), tvds.of_node(b1));
        let rs = routes(&RouteInput {
            graph: &g,
            tvds: &tvds,
            signals: &signals,
            diverge_kmh: &|_| 25.0,
            line_speed_kmh: &|_| 100.0,
        });
        // 出発：a の直進（定位）と、渡り線経由で b へ（a1 反位・b1 反位）の2つ。どちらも車止めまで
        let straight = rs.iter().position(|r| r.entry == 1 && !r.diverging()).unwrap();
        let cross = rs.iter().position(|r| r.entry == 1 && r.diverging()).unwrap();
        assert_eq!(rs[straight].points, vec![(a1, SwitchPos::Normal)]);
        assert_eq!(
            rs[cross].points,
            vec![(a1, SwitchPos::Reverse), (b1, SwitchPos::Reverse)]
        );
        assert_eq!(rs[cross].speed_kmh, 25.0);
        assert!(rs[cross].exit.is_none() && rs[cross].overlap.is_empty());
        // 側面防護：a を直進するとき、渡り線の先の b1 を定位（b 側）に固定する
        assert_eq!(rs[straight].flank, vec![(b1, SwitchPos::Normal)]);
        // 入換進路：b の直進（b1 定位、背向）。過走余裕なし
        let shunt = rs.iter().position(|r| r.entry == 2).unwrap();
        assert_eq!(rs[shunt].kind, RouteKind::Shunt);
        assert_eq!(rs[shunt].points, vec![(b1, SwitchPos::Normal)]);
        // a の直進と b の直進は同時に設定できる（側面防護の向きが合う）。渡り線は両方と競合
        assert!(conflict(&rs[straight], &rs[shunt]).is_empty());
        assert!(conflict(&rs[cross], &rs[straight]).contains(&ConflictKind::PointMismatch));
        assert!(!conflict(&rs[cross], &rs[shunt]).is_empty());
    }
}

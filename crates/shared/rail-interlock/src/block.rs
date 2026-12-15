//! 閉塞方式（04章 §8、SIG-003・SIG-008、T-211）：駅間区間と、区間ごとの閉塞方式。
//!
//! - 駅間区間：駅の外が半分以上の、分岐器のない一続きの線路（[`Chain`]。閉塞信号を置く所と同じ）
//! - 複線：同じ2駅を結ぶ駅間区間が2本以上あれば複線。左側通行で、各線の向きを決める
//! - 方式（[`BlockMethod`]）：既定は複線＝自動閉塞、単線＝単線自動閉塞（シンプル設定 SIM-019）
//!
//! 連動（[`crate::Interlocking`]）は、進路が通る駅間区間の方式に従って進路の設定を断る。
//! INV-5：単線の駅間区間では、同時に一方向の進路しか開かない。
//!
//! trace: T-211

use crate::chain::Chain;
use crate::route::Route;
use crate::tvd::TvdMap;
use rail_track::{SegmentId, TrackGraph};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 票券閉塞の授受時間の既定 [s]
pub const DEFAULT_EXCHANGE_S: f64 = 30.0;

/// 閉塞方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockMethod {
    /// 自動閉塞（複線）：決まった向きだけ。閉塞区間ごとに続行できる
    Auto,
    /// 単線自動閉塞：方向てこで向きを決め、その向きだけ。続行できる
    SingleAuto,
    /// 特殊自動閉塞相当：駅間を1閉塞（駅間に1列車）
    SingleOne,
    /// 票券閉塞相当：通票を持つ列車だけ（駅間に1列車、授受時間）
    Token,
    /// 移動閉塞（CBTC 相当）：向きは単線自動閉塞と同じ。間隔は先行列車の後端から
    Moving,
}

impl BlockMethod {
    pub const ALL: [BlockMethod; 5] = [
        BlockMethod::Auto,
        BlockMethod::SingleAuto,
        BlockMethod::SingleOne,
        BlockMethod::Token,
        BlockMethod::Moving,
    ];
    pub fn code(self) -> &'static str {
        match self {
            BlockMethod::Auto => "auto",
            BlockMethod::SingleAuto => "single_auto",
            BlockMethod::SingleOne => "single_one",
            BlockMethod::Token => "token",
            BlockMethod::Moving => "moving",
        }
    }
    pub fn from_code(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.code() == s)
    }
    pub fn label_ja(self) -> &'static str {
        match self {
            BlockMethod::Auto => "自動閉塞",
            BlockMethod::SingleAuto => "単線自動閉塞",
            BlockMethod::SingleOne => "特殊自動閉塞相当（駅間1閉塞）",
            BlockMethod::Token => "票券閉塞相当（通票）",
            BlockMethod::Moving => "移動閉塞",
        }
    }
    /// 方向てこで向きを決める（両方向に走れる）
    pub fn directional(self) -> bool {
        self != BlockMethod::Auto
    }
    /// 駅間に1列車だけ
    pub fn one_train(self) -> bool {
        matches!(self, BlockMethod::SingleOne | BlockMethod::Token)
    }
    /// 占有時間の計算（T-501）での扱い
    pub fn headway_model(self) -> HeadwayModel {
        match self {
            BlockMethod::Auto => HeadwayModel::BlockSections,
            BlockMethod::SingleAuto => HeadwayModel::DirectionalBlockSections,
            BlockMethod::SingleOne => HeadwayModel::WholeSection,
            BlockMethod::Token => HeadwayModel::WholeSectionPlusExchange,
            BlockMethod::Moving => HeadwayModel::Continuous,
        }
    }
}

/// 占有時間の計算での扱い（04章 §8 の表）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadwayModel {
    /// 閉塞区間単位
    BlockSections,
    /// 駅間全体を方向付きの資源＋閉塞区間（続行できる）
    DirectionalBlockSections,
    /// 駅間全体を1つの資源
    WholeSection,
    /// 駅間全体を1つの資源＋通票の授受時間（停車に加える）
    WholeSectionPlusExchange,
    /// 連続（先行列車の後端からの制動距離）
    Continuous,
}

impl HeadwayModel {
    pub fn label_ja(self) -> &'static str {
        match self {
            HeadwayModel::BlockSections => "閉塞区間ごと",
            HeadwayModel::DirectionalBlockSections => "駅間を方向付きで押さえ、閉塞区間ごとに続行",
            HeadwayModel::WholeSection => "駅間全体で1列車",
            HeadwayModel::WholeSectionPlusExchange => "駅間全体で1列車＋通票の授受時間",
            HeadwayModel::Continuous => "先行列車の後端から連続",
        }
    }
}

/// 駅間区間。
#[derive(Debug, Clone)]
pub struct Section {
    /// 区間の目印（区間の線路のうち最も小さい ID。線路を分けても変わりにくい）
    pub key: SegmentId,
    pub chain: Chain,
    /// 始まり・終わりの側の駅（順方向の始まり、終わり）
    pub ends: [Option<i64>; 2],
    pub double: bool,
    /// 複線で、この線を順方向に走るなら Some(true)、逆方向なら Some(false)
    pub fixed_forward: Option<bool>,
    /// 区間の中だけにある軌道回路
    pub tvds: Vec<usize>,
}

impl Section {
    pub fn length_m(&self) -> f64 {
        self.chain.length_m
    }
    pub fn segments(&self) -> impl Iterator<Item = SegmentId> + '_ {
        self.chain.steps.iter().map(|t| t.seg)
    }
    /// 既定の方式（複線＝自動閉塞、単線＝単線自動閉塞）
    pub fn default_method(&self) -> BlockMethod {
        if self.double {
            BlockMethod::Auto
        } else {
            BlockMethod::SingleAuto
        }
    }
    /// この区間で選べる方式（自動閉塞は複線だけ）
    pub fn allows(&self, m: BlockMethod) -> bool {
        m != BlockMethod::Auto || self.double
    }
}

/// 線路の端の節点の側の駅（線路が駅の中ならその駅、外なら節点につながる駅の中の線路の駅）。
fn end_station(
    g: &TrackGraph,
    station_of: &BTreeMap<SegmentId, i64>,
    seg: SegmentId,
    node: rail_track::NodeId,
) -> Option<i64> {
    if let Some(s) = station_of.get(&seg) {
        return Some(*s);
    }
    g.segments_at(node)
        .into_iter()
        .filter(|s| *s != seg)
        .find_map(|s| station_of.get(&s).copied())
}

/// 線の向きを決める材料（区間の番号、駅 a → b が順方向か、a 側の端、b 側の端、中ほど）。経度・緯度
type LineGeo = (usize, bool, (f64, f64), (f64, f64), (f64, f64));

/// 線路網の駅間区間を求める。
pub fn find_sections(g: &TrackGraph, station_of: &BTreeMap<SegmentId, i64>, tvds: &TvdMap) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    for c in Chain::all(g) {
        if c.length_m <= 0.0 {
            continue;
        }
        let outside: f64 = c
            .steps
            .iter()
            .zip(&c.lens)
            .filter(|(t, _)| !station_of.contains_key(&t.seg))
            .map(|(_, l)| *l)
            .sum();
        if outside < c.length_m * 0.5 {
            continue;
        }
        let (Some(first), Some(last)) = (c.steps.first().copied(), c.steps.last().copied()) else {
            continue;
        };
        let start_node = g.segment(first.seg).map(|s| s.exit(first.dir.reversed()));
        let end_node = g.segment(last.seg).map(|s| s.exit(last.dir));
        let ends = [
            start_node.and_then(|n| end_station(g, station_of, first.seg, n)),
            end_node.and_then(|n| end_station(g, station_of, last.seg, n)),
        ];
        let segs: BTreeSet<SegmentId> = c.steps.iter().map(|t| t.seg).collect();
        let key = *segs.iter().next().unwrap_or(&first.seg);
        let tv: Vec<usize> = tvds
            .tvds
            .iter()
            .filter(|t| !t.pieces.is_empty() && t.pieces.iter().all(|p| segs.contains(&p.seg)))
            .map(|t| t.index)
            .collect();
        out.push(Section {
            key,
            chain: c,
            ends,
            double: false,
            fixed_forward: None,
            tvds: tv,
        });
    }
    // 複線：同じ2駅を結ぶ区間が2本以上
    let mut groups: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, s) in out.iter().enumerate() {
        if let [Some(a), Some(b)] = s.ends {
            if a != b {
                groups.entry((a.min(b), a.max(b))).or_default().push(i);
            }
        }
    }
    for ((a, _), idx) in groups {
        if idx.len() < 2 {
            continue;
        }
        // 駅 a から b への向きで、左にある線が a → b（左側通行）。中ほどの位置で比べる
        let geo: Vec<LineGeo> = idx
            .iter()
            .filter_map(|i| {
                let s = &out[*i];
                let fwd_ab = s.ends[0] == Some(a);
                let pts: Vec<(f64, f64)> = s
                    .chain
                    .steps
                    .iter()
                    .filter_map(|t| Some((t.dir, g.segment(t.seg)?)))
                    .flat_map(|(dir, seg)| [seg.entry(dir), seg.exit(dir)])
                    .filter_map(|n| g.node(n))
                    .map(|n| (n.pos.lon, n.pos.lat))
                    .collect();
                let first = *pts.first()?;
                let last = *pts.last()?;
                let mid = (
                    pts.iter().map(|p| p.0).sum::<f64>() / pts.len() as f64,
                    pts.iter().map(|p| p.1).sum::<f64>() / pts.len() as f64,
                );
                let (from, to) = if fwd_ab { (first, last) } else { (last, first) };
                Some((*i, fwd_ab, from, to, mid))
            })
            .collect();
        let Some(&(_, _, from, to, _)) = geo.first() else {
            continue;
        };
        let center = (
            geo.iter().map(|g| g.4 .0).sum::<f64>() / geo.len() as f64,
            geo.iter().map(|g| g.4 .1).sum::<f64>() / geo.len() as f64,
        );
        let k = from.1.to_radians().cos().max(1e-6);
        let d = ((to.0 - from.0) * k, to.1 - from.1);
        for (i, fwd_ab, _, _, mid) in geo {
            let v = ((mid.0 - center.0) * k, mid.1 - center.1);
            let left = d.0 * v.1 - d.1 * v.0 > 0.0;
            out[i].double = true;
            // 左の線は a → b、右の線は b → a
            out[i].fixed_forward = Some(if left { fwd_ab } else { !fwd_ab });
        }
    }
    out
}

/// 進路が通る駅間区間（区間の番号、順方向か、駅間に入る進路か）。区間を2つ通る進路は最初のもの。
pub fn route_sections(routes: &[Route], sections: &[Section]) -> Vec<Option<(usize, bool, bool)>> {
    let seg_of: BTreeMap<SegmentId, usize> = sections
        .iter()
        .enumerate()
        .flat_map(|(i, s)| s.segments().map(move |g| (g, i)))
        .collect();
    routes
        .iter()
        .map(|r| {
            let (k, sp) = r
                .path
                .iter()
                .enumerate()
                .find(|(_, sp)| seg_of.contains_key(&sp.seg))?;
            let s = seg_of[&sp.seg];
            let fwd = sections[s].chain.is_forward(sp.seg, sp.dir)?;
            // 始端が区間の外（駅の中）なら、駅間に入る進路
            Some((s, fwd, k > 0))
        })
        .collect()
}

/// 連動に渡す、区間ごとの設定。
#[derive(Debug, Clone, PartialEq)]
pub struct BlockSetup {
    pub method: BlockMethod,
    pub fixed_forward: Option<bool>,
    pub tvds: Vec<usize>,
}

impl BlockSetup {
    pub fn of(s: &Section, method: Option<BlockMethod>) -> Self {
        Self {
            method: method.filter(|m| s.allows(*m)).unwrap_or(s.default_method()),
            fixed_forward: s.fixed_forward,
            tvds: s.tvds.clone(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::interlock::{Refusal, RouteState, TokenAt};
    use crate::testutil::{interlocking_with, layout, sections, two_stations, Layout};
    use crate::Interlocking;
    use rail_core::geo::LonLat;

    fn setup(method: Option<BlockMethod>) -> (Layout, Interlocking) {
        let (g, st) = two_stations();
        let l = layout(g, &st);
        let il = interlocking_with(&l, method);
        (l, il)
    }

    /// 駅間（中の区間）で、駅 A から東へ出る進路と駅 B から西へ出る進路
    fn opposing(l: &Layout) -> (usize, usize, usize) {
        let secs = sections(l);
        let mid = secs.iter().position(|s| s.ends == [Some(1), Some(2)]).unwrap();
        let rb = route_sections(&l.routes, &secs);
        // 区間に入る出発進路（駅の中から始まる）で、向きが逆のもの
        let a_east = (0..l.routes.len())
            .find(|r| rb[*r] == Some((mid, true, true)))
            .unwrap();
        let b_west = (0..l.routes.len())
            .find(|r| rb[*r] == Some((mid, false, true)))
            .unwrap();
        (mid, a_east, b_west)
    }

    #[test]
    fn sections_of_two_stations() {
        let (l, _) = setup(None);
        let secs = sections(&l);
        assert_eq!(secs.len(), 3);
        let ends: Vec<_> = secs.iter().map(|s| s.ends).collect();
        assert!(ends.contains(&[Some(1), Some(2)]));
        assert!(ends.contains(&[None, Some(1)]) || ends.contains(&[Some(1), None]));
        for s in &secs {
            assert!(!s.double && s.fixed_forward.is_none());
            assert_eq!(s.default_method(), BlockMethod::SingleAuto);
            assert!(!s.allows(BlockMethod::Auto));
            assert!(!s.tvds.is_empty());
        }
        // 区間の軌道回路は区間の中だけ（駅の分岐器の軌道回路は入らない）
        let mid = secs.iter().find(|s| s.ends == [Some(1), Some(2)]).unwrap();
        for n in
            l.g.nodes()
                .filter(|n| matches!(n.kind, rail_track::NodeKind::Switch(_)))
        {
            assert!(!mid.tvds.contains(&l.tvds.of_node(n.id).unwrap()));
        }
        // 自動閉塞を単線に指定しても既定に戻る
        assert_eq!(
            BlockSetup::of(mid, Some(BlockMethod::Auto)).method,
            BlockMethod::SingleAuto
        );
        assert_eq!(
            BlockMethod::Token.headway_model(),
            HeadwayModel::WholeSectionPlusExchange
        );
        assert_eq!(BlockMethod::from_code("single_one"), Some(BlockMethod::SingleOne));
    }

    /// AC（T-211）：単線で対向の進路が同時に開通しない
    #[test]
    fn single_track_never_opens_both_directions() {
        let (l, mut il) = setup(None);
        let (mid, a_east, b_west) = opposing(&l);
        // 2つの進路は軌道回路を共有しない（競合表では競合にならない）。それでも閉塞方式が断る
        assert!(crate::route::conflict(&l.routes[a_east], &l.routes[b_west]).is_empty());
        il.request(a_east).unwrap();
        assert_eq!(il.state(a_east), RouteState::Cleared);
        assert_eq!(il.block_lever(mid), Some(true));
        assert_eq!(il.request(b_west), Err(Refusal::BlockDirection { section: mid }));
        // 区間の中の閉塞信号の逆向きの進路も断る。同じ向きの続行はできる
        let secs = sections(&l);
        let rb = route_sections(&l.routes, &secs);
        let inner_west = (0..l.routes.len())
            .filter(|r| rb[*r] == Some((mid, false, false)))
            .find(|r| crate::route::conflict(&l.routes[*r], &l.routes[a_east]).is_empty())
            .unwrap();
        let inner_east = (0..l.routes.len())
            .filter(|r| rb[*r] == Some((mid, true, false)))
            .find(|r| crate::route::conflict(&l.routes[*r], &l.routes[a_east]).is_empty())
            .unwrap();
        assert_eq!(
            il.request(inner_west),
            Err(Refusal::BlockDirection { section: mid })
        );
        il.request(inner_east).unwrap();
        il.check().unwrap();
        // 進路を取り消しても、区間に列車がいる間は向きを変えない
        il.cancel(a_east).unwrap();
        il.cancel(inner_east).unwrap();
        let t = secs[mid].tvds[0];
        il.occupy(t);
        assert_eq!(il.request(b_west), Err(Refusal::BlockDirection { section: mid }));
        il.vacate(t);
        // 区間が空けば向きを変えられる
        il.request(b_west).unwrap();
        assert_eq!(il.block_lever(mid), Some(false));
        assert_eq!(il.request(a_east), Err(Refusal::BlockDirection { section: mid }));
        il.check().unwrap();
    }

    #[test]
    fn one_train_and_token() {
        // 駅間1閉塞：同じ向きでも、駅間に入る進路は1つだけ
        let (l, mut il) = setup(Some(BlockMethod::SingleOne));
        let (mid, a_east, b_west) = opposing(&l);
        il.request(a_east).unwrap();
        let a_east2 = (0..l.routes.len())
            .find(|r| *r != a_east && il.route_block(*r) == Some((mid, true, true)))
            .unwrap();
        il.cancel(a_east).unwrap();
        let t = sections(&l)[mid].tvds[3];
        il.occupy(t);
        assert_eq!(il.request(a_east2), Err(Refusal::BlockOccupied { section: mid }));
        il.vacate(t);
        il.request(a_east2).unwrap();
        il.cancel(a_east2).unwrap();
        // 票券：通票は区間の始まりの側（駅 A）。駅 B からは入れない
        let (l, mut il) = setup(Some(BlockMethod::Token));
        let secs = sections(&l);
        assert_eq!(il.token_at(mid), Some(TokenAt::End { start: true }));
        assert_eq!(il.request(b_west), Err(Refusal::NoToken { section: mid }));
        // 駅 A から入る：列車が出発信号を越えると通票は区間へ、区間を出ると駅 B へ
        il.request(a_east).unwrap();
        let r = l.routes[a_east].clone();
        let ap = r.approach_tvd.unwrap();
        il.occupy(ap);
        il.occupy(r.tvds[0]);
        il.vacate(ap);
        assert_eq!(il.token_at(mid), Some(TokenAt::InSection { forward: true }));
        assert_eq!(il.request(b_west), Err(Refusal::BlockDirection { section: mid }));
        // 列車を進路の最後まで動かし、区間の外へ消す
        let mut prev = r.tvds[0];
        for t in r.tvds.iter().skip(1) {
            il.occupy(*t);
            il.vacate(prev);
            prev = *t;
        }
        il.vacate(prev);
        for t in &secs[mid].tvds {
            assert!(!il.tvd_occupied(*t));
        }
        assert_eq!(il.token_at(mid), Some(TokenAt::End { start: false }));
        il.request(b_west).unwrap();
        il.check().unwrap();
    }

    #[test]
    fn double_track_fixed_directions() {
        use crate::{generate, AspectSystem, BrakeSpec, GenInput};
        // 駅1（x=0）と駅2（x=6000 m）を結ぶ2本の線。北（緯度 +）の線と南の線。左側通行なので、東へ向かう列車は北の線
        let mut g = TrackGraph::new();
        let deg = |x: f64, y: f64| LonLat::new(139.0 + x / 90_000.0, 35.0 + y / 111_000.0);
        let mut station_of = BTreeMap::new();
        let mut track = |y: f64, reverse: bool| {
            let xs = [0.0, 600.0, 5400.0, 6000.0];
            let mut ns: Vec<_> = xs
                .iter()
                .map(|x| g.add_node(deg(*x, y), rail_track::NodeKind::Plain))
                .collect();
            if reverse {
                ns.reverse();
            }
            g.set_kind(ns[0], rail_track::NodeKind::BufferStop).unwrap();
            g.set_kind(ns[3], rail_track::NodeKind::BufferStop).unwrap();
            let s0 = g.add_segment(ns[0], ns[1], 600.0).unwrap();
            let s1 = g.add_segment(ns[1], ns[2], 4800.0).unwrap();
            let s2 = g.add_segment(ns[2], ns[3], 600.0).unwrap();
            (s0, s1, s2, reverse)
        };
        // 南の線は西向きに作る（線路の向きと走る向きが違っても決められる）
        let north = track(5.0, false);
        let south = track(-5.0, true);
        for (s0, _, s2, rev) in [north, south] {
            station_of.insert(s0, if rev { 2 } else { 1 });
            station_of.insert(s2, if rev { 1 } else { 2 });
        }
        let out = generate(&GenInput {
            graph: &g,
            station_of: &station_of,
            switch_number: &|_| 10,
            line_speed_kmh: &|_| 100.0,
            downhill_permil: &|_, _, _, _| 0.0,
            system: AspectSystem::Five,
            brake: BrakeSpec::default(),
            keep_joints: &[],
            keep_signals: &[],
        });
        let tvds = TvdMap::build(&g, out.joints.iter());
        let secs = find_sections(&g, &station_of, &tvds);
        assert_eq!(secs.len(), 2);
        for s in &secs {
            assert!(s.double);
            assert_eq!(s.default_method(), BlockMethod::Auto);
            let fwd = s.fixed_forward.unwrap();
            let north_line = s.segments().any(|x| x == north.1);
            // 順方向が東（駅1 → 駅2）か
            let fwd_is_east = s.ends[0] == Some(1);
            assert_eq!(fwd == fwd_is_east, north_line, "北の線は東向き、南の線は西向き");
        }
        // 連動：決まった向きと逆の進路は断る
        let signals: Vec<(i64, crate::Signal)> = (1..)
            .zip(&out.signals)
            .map(|(i, s)| {
                (
                    i,
                    crate::Signal {
                        name: String::new(),
                        loc: s.loc,
                        dir: s.dir,
                        kind: s.kind,
                        aspects: AspectSystem::Five,
                        sight_m: None,
                        origin: crate::Origin::Auto,
                    },
                )
            })
            .collect();
        let routes = crate::routes(&crate::RouteInput {
            graph: &g,
            tvds: &tvds,
            signals: &signals,
            diverge_kmh: &|_| 45.0,
            line_speed_kmh: &|_| 100.0,
        });
        let rb = route_sections(&routes, &secs);
        let mut il = Interlocking::new(routes.clone(), tvds.tvds.len(), &[]);
        il.set_blocks(secs.iter().map(|s| BlockSetup::of(s, None)).collect(), rb.clone());
        let mut ok = 0;
        let mut refused = 0;
        for (r, b) in rb.iter().enumerate() {
            let Some((s, f, _)) = b else { continue };
            match il.request(r) {
                Ok(()) => {
                    assert_eq!(Some(*f), secs[*s].fixed_forward);
                    ok += 1;
                    il.cancel(r).unwrap();
                }
                Err(Refusal::BlockDirection { .. }) => {
                    assert_ne!(Some(*f), secs[*s].fixed_forward);
                    refused += 1;
                }
                Err(e) => panic!("{e:?}"),
            }
        }
        assert!(ok > 0 && refused > 0);
        // 単線自動閉塞にすれば複線の各線も両方向に走れる
        il.set_blocks(
            secs.iter()
                .map(|s| BlockSetup::of(s, Some(BlockMethod::SingleAuto)))
                .collect(),
            rb.clone(),
        );
        let against = rb
            .iter()
            .position(|b| b.is_some_and(|(s, f, _)| Some(f) != secs[s].fixed_forward))
            .unwrap();
        il.request(against).unwrap();
        il.check().unwrap();
    }

    #[test]
    fn double_track_reversed_end_steps_keep_left_hand_traffic() {
        // 先頭・末尾の step が BtoA の複線でも、端点の向きを保って左側通行（北の線が東向き・南の線が西向き）になる
        let mut g = TrackGraph::new();
        let deg = |x: f64, y: f64| LonLat::new(139.0 + x / 90_000.0, 35.0 + y / 111_000.0);
        let mut station_of = BTreeMap::new();
        let mut track = |y: f64| {
            let n_st1 = g.add_node(deg(-600.0, y), rail_track::NodeKind::BufferStop);
            let n0 = g.add_node(deg(0.0, y), rail_track::NodeKind::Plain);
            let n1 = g.add_node(deg(3100.0, y), rail_track::NodeKind::Plain);
            let n2 = g.add_node(deg(2900.0, y + 200.0), rail_track::NodeKind::Plain);
            let n3 = g.add_node(deg(6000.0, y + 200.0), rail_track::NodeKind::Plain);
            let n_st2 = g.add_node(deg(6600.0, y + 200.0), rail_track::NodeKind::BufferStop);
            // 中央の s_mid を最初に登録して Chain の種にし、両側の s_w・s_e が BtoA になるように組む
            let s_mid = g.add_segment(n1, n2, 283.0).unwrap();
            let s_w = g.add_segment(n1, n0, 3100.0).unwrap();
            let s_e = g.add_segment(n3, n2, 3100.0).unwrap();
            let st1 = g.add_segment(n_st1, n0, 600.0).unwrap();
            let st2 = g.add_segment(n3, n_st2, 600.0).unwrap();
            g.set_kind(
                n0,
                rail_track::NodeKind::Switch(rail_track::SwitchLegs {
                    toe: s_w,
                    branches: vec![st1],
                }),
            )
            .unwrap();
            g.set_kind(
                n3,
                rail_track::NodeKind::Switch(rail_track::SwitchLegs {
                    toe: s_e,
                    branches: vec![st2],
                }),
            )
            .unwrap();
            station_of.insert(st1, 1);
            station_of.insert(st2, 2);
            s_mid
        };
        let north = track(5.0);
        let _south = track(-5.0);
        let tvds = TvdMap::build(&g, []);
        let secs = find_sections(&g, &station_of, &tvds);
        assert_eq!(secs.len(), 2);
        for s in &secs {
            assert!(s.double);
            assert_eq!(s.chain.steps.first().unwrap().dir, rail_track::Dir::BtoA);
            assert_eq!(s.chain.steps.last().unwrap().dir, rail_track::Dir::BtoA);
            let fwd = s.fixed_forward.unwrap();
            let north_line = s.segments().any(|x| x == north);
            let fwd_is_east = s.ends[0] == Some(1);
            assert_eq!(fwd == fwd_is_east, north_line, "北の線は東向き、南の線は西向き");
        }
    }
}

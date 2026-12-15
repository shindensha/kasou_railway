//! テスト用の線路網。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rail_core::geo::LonLat;
use rail_track::{NodeKind, SegmentId, SwitchLegs, TrackGraph};
use std::collections::BTreeMap;

/// 単線の駅間：駅 A（行違い）─ 6 km ─ 駅 B（行違い）。駅の外は普通の接続点で分かれている。
pub(crate) fn two_stations() -> (TrackGraph, BTreeMap<SegmentId, i64>) {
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

/// 自動配置した信号・軌道回路・進路。
pub(crate) struct Layout {
    pub g: TrackGraph,
    pub tvds: crate::TvdMap,
    pub signals: Vec<(i64, crate::Signal)>,
    pub routes: Vec<crate::Route>,
    pub station_of: BTreeMap<SegmentId, i64>,
}

/// 信号を自動で置き、進路を作る（分岐器の反位側は 45 km/h、線路は 100 km/h）。
pub(crate) fn layout(g: TrackGraph, station_of: &BTreeMap<SegmentId, i64>) -> Layout {
    use crate::{generate, AspectSystem, BrakeSpec, GenInput, Origin, Signal};
    let out = generate(&GenInput {
        graph: &g,
        station_of,
        switch_number: &|_| 10,
        line_speed_kmh: &|_| 100.0,
        downhill_permil: &|_, _, _, _| 0.0,
        system: AspectSystem::Five,
        brake: BrakeSpec::default(),
        keep_joints: &[],
        keep_signals: &[],
    });
    let tvds = crate::TvdMap::build(&g, out.joints.iter());
    let signals: Vec<(i64, Signal)> = (1..)
        .zip(&out.signals)
        .map(|(i, s)| {
            (
                i,
                Signal {
                    name: format!("{}{i}", s.kind.label_ja()),
                    loc: s.loc,
                    dir: s.dir,
                    kind: s.kind,
                    aspects: AspectSystem::Five,
                    sight_m: None,
                    origin: Origin::Auto,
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
    Layout {
        g,
        tvds,
        signals,
        routes,
        station_of: station_of.clone(),
    }
}

/// 駅間区間
pub(crate) fn sections(l: &Layout) -> Vec<crate::Section> {
    crate::find_sections(&l.g, &l.station_of, &l.tvds)
}

/// 連動装置（分岐器はすべて定位から）。閉塞方式は既定（単線＝単線自動閉塞、複線＝自動閉塞）か `method`。
pub(crate) fn interlocking_with(l: &Layout, method: Option<crate::BlockMethod>) -> crate::Interlocking {
    let mut il = interlocking(l);
    let secs = sections(l);
    let setups = secs.iter().map(|s| crate::BlockSetup::of(s, method)).collect();
    il.set_blocks(setups, crate::route_sections(&l.routes, &secs));
    il
}

/// 連動装置（分岐器はすべて定位から、閉塞方式なし）。
pub(crate) fn interlocking(l: &Layout) -> crate::Interlocking {
    let sw: Vec<_> =
        l.g.nodes()
            .filter(|n| matches!(n.kind, NodeKind::Switch(_)))
            .map(|n| (n.id, l.tvds.of_node(n.id)))
            .collect();
    crate::Interlocking::new(l.routes.clone(), l.tvds.tvds.len(), &sw)
}

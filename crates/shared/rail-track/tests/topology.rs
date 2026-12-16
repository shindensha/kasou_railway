//! T-104 受け入れ：接続・分岐・ループの到達可能性、孤立端点の検出。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rail_core::geo::LonLat;
use rail_track::{Dir, IssueKind, NodeKind, SwitchLegs, TrackGraph, Travel};

fn p(i: f64) -> LonLat {
    LonLat::new(139.0 + i * 0.001, 35.0)
}

/// A(車止め) —s1— B —s2— C(車止め)
#[test]
fn straight_line_connects_both_ways() {
    let mut g = TrackGraph::new();
    let a = g.add_node(p(0.0), NodeKind::BufferStop);
    let b = g.add_node(p(1.0), NodeKind::Plain);
    let c = g.add_node(p(2.0), NodeKind::BufferStop);
    let s1 = g.add_segment(a, b, 100.0).unwrap();
    let s2 = g.add_segment(b, c, 100.0).unwrap();
    assert!(g.validate().is_empty(), "{:?}", g.validate());
    assert!(g.can_reach(
        Travel {
            seg: s1,
            dir: Dir::AtoB
        },
        s2
    ));
    assert!(g.can_reach(
        Travel {
            seg: s2,
            dir: Dir::BtoA
        },
        s1
    ));
    // 向きを変えずに逆戻りはできない（車止めで止まる）
    let r = g.reachable(Travel {
        seg: s1,
        dir: Dir::AtoB,
    });
    assert!(!r.contains(&Travel {
        seg: s1,
        dir: Dir::BtoA
    }));
    assert_eq!(
        g.route(
            Travel {
                seg: s1,
                dir: Dir::AtoB
            },
            s2
        )
        .map(|v| v.len()),
        Some(2)
    );
}

/// 分岐器 S：先端 t、定位 n、反位 r。
///     A —t— S —n— N(車止め)
///             \—r— R(車止め)
#[test]
fn switch_allows_toe_to_branches_but_not_branch_to_branch() {
    let mut g = TrackGraph::new();
    let a = g.add_node(p(0.0), NodeKind::BufferStop);
    let s = g.add_node(p(1.0), NodeKind::Plain);
    let n = g.add_node(p(2.0), NodeKind::BufferStop);
    let r = g.add_node(p(2.1), NodeKind::BufferStop);
    let t = g.add_segment(a, s, 50.0).unwrap();
    let sn = g.add_segment(s, n, 50.0).unwrap();
    let sr = g.add_segment(s, r, 50.0).unwrap();
    // 分岐器にする前は「分岐器なしの3本接続」
    assert_eq!(
        g.validate().iter().map(|i| i.kind.clone()).collect::<Vec<_>>(),
        vec![IssueKind::JunctionWithoutSwitch]
    );
    g.set_kind(
        s,
        NodeKind::Switch(SwitchLegs {
            toe: t,
            branches: vec![sn, sr],
        }),
    )
    .unwrap();
    assert!(g.validate().is_empty());
    let from_toe = Travel {
        seg: t,
        dir: Dir::AtoB,
    };
    assert!(g.can_reach(from_toe, sn) && g.can_reach(from_toe, sr));
    // 定位から反位へは直接行けない（先端側へ抜けるだけ）
    let from_normal = Travel {
        seg: sn,
        dir: Dir::BtoA,
    };
    assert!(g.can_reach(from_normal, t));
    assert!(!g.can_reach(from_normal, sr));
}

/// ループ線（バルーン）：本線 m から分岐器 S に入り、ループ l1・l2 を回って S の反対側の脚に戻る。
///  A —m— S —l1— X —l2— S（反位側）
#[test]
fn balloon_loop_turns_trains_around() {
    let mut g = TrackGraph::new();
    let a = g.add_node(p(0.0), NodeKind::BufferStop);
    let s = g.add_node(p(1.0), NodeKind::Plain);
    let x = g.add_node(p(2.0), NodeKind::Plain);
    let m = g.add_segment(a, s, 100.0).unwrap();
    let l1 = g.add_segment(s, x, 300.0).unwrap();
    let l2 = g.add_segment(x, s, 320.0).unwrap();
    g.set_kind(
        s,
        NodeKind::Switch(SwitchLegs {
            toe: m,
            branches: vec![l1, l2],
        }),
    )
    .unwrap();
    assert!(g.validate().is_empty(), "{:?}", g.validate());
    let inbound = Travel {
        seg: m,
        dir: Dir::AtoB,
    };
    let r = g.reachable(inbound);
    // ループを回って本線を逆向き（A 行き）に戻れる
    assert!(r.contains(&Travel {
        seg: m,
        dir: Dir::BtoA
    }));
    assert!(
        r.contains(&Travel {
            seg: l1,
            dir: Dir::AtoB
        }) && r.contains(&Travel {
            seg: l2,
            dir: Dir::BtoA
        })
    );
}

/// 三角線（デルタ線）：3つの分岐器で向きを変えられる。
#[test]
fn wye_reverses_direction() {
    let mut g = TrackGraph::new();
    let w = g.add_node(p(0.0), NodeKind::BufferStop);
    let e = g.add_node(p(4.0), NodeKind::BufferStop);
    let tail = g.add_node(p(2.0), NodeKind::BufferStop);
    let s1 = g.add_node(p(1.0), NodeKind::Plain);
    let s2 = g.add_node(p(3.0), NodeKind::Plain);
    let s3 = g.add_node(p(2.05), NodeKind::Plain);
    let mw = g.add_segment(w, s1, 100.0).unwrap();
    let main = g.add_segment(s1, s2, 200.0).unwrap();
    let me = g.add_segment(s2, e, 100.0).unwrap();
    let leg1 = g.add_segment(s1, s3, 150.0).unwrap();
    let leg2 = g.add_segment(s2, s3, 150.0).unwrap();
    let stub = g.add_segment(s3, tail, 80.0).unwrap();
    g.set_kind(
        s1,
        NodeKind::Switch(SwitchLegs {
            toe: mw,
            branches: vec![main, leg1],
        }),
    )
    .unwrap();
    g.set_kind(
        s2,
        NodeKind::Switch(SwitchLegs {
            toe: me,
            branches: vec![main, leg2],
        }),
    )
    .unwrap();
    g.set_kind(
        s3,
        NodeKind::Switch(SwitchLegs {
            toe: stub,
            branches: vec![leg1, leg2],
        }),
    )
    .unwrap();
    assert!(g.validate().is_empty(), "{:?}", g.validate());
    // 東向きに本線を走る列車は、尻尾線で折り返す（向きを変える）までは西向きに戻れない
    let east = Travel {
        seg: mw,
        dir: Dir::AtoB,
    };
    assert!(!g.reachable(east).contains(&Travel {
        seg: mw,
        dir: Dir::BtoA
    }));
    // 尻尾線に入れる
    assert!(g.can_reach(east, stub));
    // 尻尾線から出ると、両方向の本線へ出られる
    let back = Travel {
        seg: stub,
        dir: Dir::BtoA,
    };
    assert!(g.can_reach(back, mw) && g.can_reach(back, me));
}

/// 行き違い設備：2つの分岐器の間に本線と副本線（同じ2点を結ぶ別の線路）。正常として扱う。
#[test]
fn passing_loop_is_valid_and_both_tracks_are_usable() {
    let mut g = TrackGraph::new();
    let w = g.add_node(p(0.0), NodeKind::BufferStop);
    let e = g.add_node(p(3.0), NodeKind::BufferStop);
    let s1 = g.add_node(p(1.0), NodeKind::Plain);
    let s2 = g.add_node(p(2.0), NodeKind::Plain);
    let a = g.add_segment(w, s1, 500.0).unwrap();
    let main = g.add_segment(s1, s2, 300.0).unwrap();
    let side = g.add_segment(s1, s2, 305.0).unwrap();
    let b = g.add_segment(s2, e, 500.0).unwrap();
    g.set_kind(
        s1,
        NodeKind::Switch(SwitchLegs {
            toe: a,
            branches: vec![main, side],
        }),
    )
    .unwrap();
    g.set_kind(
        s2,
        NodeKind::Switch(SwitchLegs {
            toe: b,
            branches: vec![main, side],
        }),
    )
    .unwrap();
    assert!(g.validate().is_empty(), "{:?}", g.validate());
    let east = Travel {
        seg: a,
        dir: Dir::AtoB,
    };
    assert!(g.can_reach(east, main) && g.can_reach(east, side) && g.can_reach(east, b));
}

#[test]
fn validation_finds_problems() {
    let mut g = TrackGraph::new();
    let a = g.add_node(p(0.0), NodeKind::Plain); // 孤立端点になる
    let b = g.add_node(p(1.0), NodeKind::Plain);
    let c = g.add_node(p(2.0), NodeKind::BufferStop);
    let _orphan = g.add_node(p(9.0), NodeKind::Plain);
    let s1 = g.add_segment(a, b, 10.0).unwrap();
    let s2 = g.add_segment(b, c, 10.0).unwrap();
    let s3 = g.add_segment(b, c, 10.0).unwrap(); // 重複
    let loop_n = g.add_node(p(5.0), NodeKind::Plain);
    let s4 = g.add_segment(loop_n, loop_n, 10.0).unwrap(); // 自己ループ
    let kinds: Vec<IssueKind> = g.validate().into_iter().map(|i| i.kind).collect();
    assert!(kinds.contains(&IssueKind::IsolatedEnd));
    assert!(kinds.contains(&IssueKind::OrphanNode));
    assert!(kinds.contains(&IssueKind::BufferStopNotEnd));
    assert!(kinds.contains(&IssueKind::JunctionWithoutSwitch));
    assert!(kinds.contains(&IssueKind::DuplicateSegment));
    assert!(kinds.contains(&IssueKind::SelfLoop));
    let iso = g
        .validate()
        .into_iter()
        .find(|i| i.kind == IssueKind::IsolatedEnd)
        .unwrap();
    assert_eq!(iso.nodes, vec![a]);
    assert_eq!(iso.segments, vec![s1]);
    assert_eq!(iso.to_domain().code.to_string(), "E-TRK-101");
    let _ = (s2, s3, s4);

    // 分岐器の脚が足りない・食い違う
    let mut h = TrackGraph::new();
    let x = h.add_node(p(0.0), NodeKind::BufferStop);
    let y = h.add_node(p(1.0), NodeKind::Plain);
    let z = h.add_node(p(2.0), NodeKind::BufferStop);
    let t = h.add_segment(x, y, 10.0).unwrap();
    let u = h.add_segment(y, z, 10.0).unwrap();
    h.set_kind(
        y,
        NodeKind::Switch(SwitchLegs {
            toe: t,
            branches: vec![u],
        }),
    )
    .unwrap();
    assert_eq!(
        h.validate().into_iter().map(|i| i.kind).collect::<Vec<_>>(),
        vec![IssueKind::SwitchLegMismatch]
    );
}

#[test]
fn edits_and_errors() {
    let mut g = TrackGraph::new();
    let a = g.add_node(p(0.0), NodeKind::BufferStop);
    let b = g.add_node(p(1.0), NodeKind::BufferStop);
    assert!(g.add_segment(a, b, 0.0).is_err());
    assert!(g.add_segment(a, b, f64::NAN).is_err());
    let s = g.add_segment(a, b, 10.0).unwrap();
    assert_eq!(
        g.remove_node(a).unwrap_err().to_domain().code.to_string(),
        "E-TRK-004"
    );
    g.remove_segment(s).unwrap();
    assert!(g.remove_node(a).is_ok());
    assert!(g.segments_at(b).is_empty());
    assert!(g.remove_segment(s).is_err());
}

mod prop {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        /// 一直線の線路（車止め〜n本〜車止め）なら、端から反対の端まで必ず行け、経路の長さは n。
        #[test]
        fn chain_is_fully_reachable(n in 1usize..40) {
            let mut g = TrackGraph::new();
            let mut nodes = vec![g.add_node(p(0.0), NodeKind::BufferStop)];
            for i in 1..n {
                nodes.push(g.add_node(p(i as f64), NodeKind::Plain));
            }
            nodes.push(g.add_node(p(n as f64), NodeKind::BufferStop));
            let segs: Vec<_> = nodes.windows(2).map(|w| g.add_segment(w[0], w[1], 10.0).unwrap()).collect();
            prop_assert!(g.validate().is_empty());
            let start = Travel { seg: segs[0], dir: Dir::AtoB };
            prop_assert_eq!(g.route(start, *segs.last().unwrap()).map(|r| r.len()), Some(n));
            prop_assert_eq!(g.reachable(start).len(), n);
        }
    }
}

// ---- 属性（T-115）----

mod attrs {
    use rail_core::geo::LonLat;
    use rail_track::*;

    fn p(x: f64) -> LonLat {
        LonLat::new(139.0 + x * 0.01, 35.0)
    }

    /// A ─s1─ B ─s2─ C（B は分岐器）、B ─s3─ D。s2 は交流、s3 は直流。
    fn net() -> (TrackGraph, [SegmentId; 3]) {
        let mut g = TrackGraph::new();
        let a = g.add_node(p(0.0), NodeKind::BufferStop);
        let b = g.add_node(p(1.0), NodeKind::Plain);
        let c = g.add_node(p(2.0), NodeKind::BufferStop);
        let d = g.add_node(p(3.0), NodeKind::BufferStop);
        let s1 = g.add_segment(a, b, 1000.0).unwrap_or_else(|e| panic!("{e}"));
        let s2 = g.add_segment(b, c, 1000.0).unwrap_or_else(|e| panic!("{e}"));
        let s3 = g.add_segment(b, d, 1200.0).unwrap_or_else(|e| panic!("{e}"));
        g.set_kind(
            b,
            NodeKind::Switch(SwitchLegs {
                toe: s1,
                branches: vec![s2, s3],
            }),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let ac = TrackAttrs {
            electrification: Electrification::AC20K_50,
            dead_section: Some(DeadSection::DcAc),
            ..TrackAttrs::default()
        };
        g.set_attrs(s2, ac).unwrap_or_else(|e| panic!("{e}"));
        (g, [s1, s2, s3])
    }

    #[test]
    fn incompatible_vehicles_are_excluded_from_routes() {
        let (g, [s1, s2, s3]) = net();
        let from = Travel {
            seg: s1,
            dir: Dir::AtoB,
        };
        // 属性を見ない経路探索では両方へ行ける
        assert!(g.route(from, s2).is_some() && g.route(from, s3).is_some());
        // 直流電気機関車は交流区間に入れない
        let dc = VehicleCompat::dc_electric_narrow();
        assert!(g.route_for(from, s3, &dc).is_some());
        assert_eq!(g.route_for(from, s2, &dc), None);
        assert!(!g.reachable_for(from, &dc).iter().any(|t| t.seg == s2));
        // ディーゼル機関車はどちらへも行ける
        let dsl = VehicleCompat::diesel_narrow();
        assert!(g.route_for(from, s2, &dsl).is_some());
        // 交直両用ならデッドセクションを越えて行ける
        let both = VehicleCompat {
            power: vec![Electrification::DC1500, Electrification::AC20K_50],
            dead_sections: vec![DeadSection::DcAc],
            ..VehicleCompat::dc_electric_narrow()
        };
        assert_eq!(g.route_for(from, s2, &both).map(|r| r.len()), Some(2));
        // 標準軌の車両は出発地点にも入れない
        let std = VehicleCompat {
            gauges: GaugeSet::STANDARD,
            ..VehicleCompat::diesel_narrow()
        };
        assert_eq!(g.route_for(from, s3, &std), None);
        assert!(g.reachable_for(from, &std).is_empty());
    }

    #[test]
    fn dual_gauge_lets_both_gauges_through() {
        let (mut g, [s1, _, s3]) = net();
        let dual = TrackAttrs {
            gauges: GaugeSet::DUAL_1067_1435,
            ..TrackAttrs::default()
        };
        g.set_attrs(s1, dual).unwrap_or_else(|e| panic!("{e}"));
        let std_attrs = TrackAttrs {
            gauges: GaugeSet::STANDARD,
            ..TrackAttrs::default()
        };
        g.set_attrs(s3, std_attrs).unwrap_or_else(|e| panic!("{e}"));
        let from = Travel {
            seg: s1,
            dir: Dir::AtoB,
        };
        let std = VehicleCompat {
            gauges: GaugeSet::STANDARD,
            ..VehicleCompat::diesel_narrow()
        };
        assert!(g.route_for(from, s3, &std).is_some(), "三線軌条から標準軌へ");
        assert!(g.route_for(from, s3, &VehicleCompat::diesel_narrow()).is_none());
        // 三線軌条を挟めば軌間の断絶ではない
        assert!(!g.validate().iter().any(|i| i.kind == IssueKind::GaugeBreak));
    }

    #[test]
    fn validation_of_attribute_boundaries() {
        let (mut g, [s1, s2, s3]) = net();
        assert!(g.validate().is_empty(), "{:?}", g.validate());
        // デッドセクションを外すと、交直の境目が警告になる
        let ac = TrackAttrs {
            electrification: Electrification::AC20K_50,
            ..TrackAttrs::default()
        };
        g.set_attrs(s2, ac).unwrap_or_else(|e| panic!("{e}"));
        let v = g.validate();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].kind, IssueKind::PowerChangeWithoutDeadSection);
        assert_eq!(v[0].segments, vec![s1, s2]);
        assert_eq!(v[0].code().to_string(), "E-TRK-110");
        // 軌間の断絶と、非電化のデッドセクション
        let bad = TrackAttrs {
            gauges: GaugeSet::STANDARD,
            electrification: Electrification::None,
            dead_section: Some(DeadSection::AcPhase),
            ..TrackAttrs::default()
        };
        g.set_attrs(s3, bad).unwrap_or_else(|e| panic!("{e}"));
        let kinds: Vec<IssueKind> = g.validate().into_iter().map(|i| i.kind).collect();
        assert!(
            kinds.contains(&IssueKind::GaugeBreak) && kinds.contains(&IssueKind::DeadSectionNotElectrified)
        );
        // 分岐器の定位と反位の間は通り抜けないので、比べない
        assert!(!g
            .validate()
            .iter()
            .any(|i| i.kind == IssueKind::GaugeBreak && i.segments == vec![s2, s3]));
    }

    #[test]
    fn attrs_default_when_missing_in_saved_data() {
        let (g, [s1, ..]) = net();
        let mut j = serde_json::to_value(g.segment(s1)).unwrap_or_default();
        if let Some(o) = j.as_object_mut() {
            o.remove("attrs");
        }
        let seg: Segment = serde_json::from_value(j).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(seg.attrs, TrackAttrs::default());
    }
}

// ---- 建築限界・軸重（FT-009）----

mod clearance {
    use rail_core::geo::LonLat;
    use rail_track::*;

    fn p(x: f64) -> LonLat {
        LonLat::new(139.0 + x * 0.01, 35.0)
    }

    fn tall_heavy() -> VehicleCompat {
        VehicleCompat {
            height_m: 4.0,
            width_m: 2.95,
            axle_load_t: 16.8,
            ..VehicleCompat::dc_electric_narrow()
        }
    }

    #[test]
    fn clearance_and_axle_load_are_checked() {
        let v = tall_heavy();
        let std = TrackAttrs::default();
        assert_eq!(std.check(&v), Ok(()), "標準の限界 4.10 m・本線 18 t に入る");
        let reduced = TrackAttrs {
            clearance: Some(Clearance::Reduced),
            ..TrackAttrs::default()
        };
        assert_eq!(
            reduced.check(&v),
            Err(Incompat::Height),
            "狭小 3.90 m に 4.0 m は入らない"
        );
        let wide = VehicleCompat {
            height_m: 3.8,
            width_m: 3.2,
            ..v.clone()
        };
        assert_eq!(std.check(&wide), Err(Incompat::Width));
        let large = TrackAttrs {
            clearance: Some(Clearance::Large),
            ..TrackAttrs::default()
        };
        assert_eq!(large.check(&wide), Ok(()));
        // 側線の既定は 16 t、指定すればその値
        let siding = TrackAttrs {
            track_class: TrackClass::Siding,
            ..TrackAttrs::default()
        };
        assert_eq!(siding.axle_load_limit_t(), DEFAULT_AXLE_LOAD_SIDING_T);
        assert_eq!(siding.check(&v), Err(Incompat::AxleLoad));
        let strong = TrackAttrs {
            max_axle_load_t: Some(17.0),
            ..siding
        };
        assert_eq!(strong.check(&v), Ok(()));
        // 0 は照査しない（古いデータ）
        let unknown = VehicleCompat {
            height_m: 0.0,
            width_m: 0.0,
            axle_load_t: 0.0,
            ..v
        };
        assert_eq!(reduced.check(&unknown), Ok(()));
        assert!(!Incompat::Height.message_ja().is_empty());
        assert_eq!(Clearance::from_code("reduced"), Some(Clearance::Reduced));
        assert_eq!(Clearance::Large.code(), "large");
    }

    /// 行き違い設備の本線が狭小の限界・弱い軌道なら、背の高い・重い車両は副本線を通る。
    #[test]
    fn route_search_avoids_restricted_tracks() {
        let mut g = TrackGraph::new();
        let w = g.add_node(p(0.0), NodeKind::BufferStop);
        let e = g.add_node(p(3.0), NodeKind::BufferStop);
        let s1 = g.add_node(p(1.0), NodeKind::Plain);
        let s2 = g.add_node(p(2.0), NodeKind::Plain);
        let a = g.add_segment(w, s1, 500.0).unwrap();
        let main = g.add_segment(s1, s2, 300.0).unwrap();
        let side = g.add_segment(s1, s2, 305.0).unwrap();
        let b = g.add_segment(s2, e, 500.0).unwrap();
        for (n, toe) in [(s1, a), (s2, b)] {
            g.set_kind(
                n,
                NodeKind::Switch(SwitchLegs {
                    toe,
                    branches: vec![main, side],
                }),
            )
            .unwrap();
        }
        let from = Travel {
            seg: a,
            dir: Dir::AtoB,
        };
        let via = |g: &TrackGraph, v: &VehicleCompat| g.route_for(from, b, v).map(|r| r[1].seg);
        let v = tall_heavy();
        assert_eq!(via(&g, &v), Some(main), "制約がなければ本線（ID の若い方）");
        g.set_attrs(
            main,
            TrackAttrs {
                clearance: Some(Clearance::Reduced),
                ..TrackAttrs::default()
            },
        )
        .unwrap();
        assert_eq!(via(&g, &v), Some(side), "背の高い車両は狭小の本線を避ける");
        let low = VehicleCompat {
            height_m: 3.8,
            ..v.clone()
        };
        assert_eq!(via(&g, &low), Some(main));
        // 副本線も軸重 15 t にすると、16.8 t の車両は通れない
        g.set_attrs(
            side,
            TrackAttrs {
                max_axle_load_t: Some(15.0),
                ..TrackAttrs::default()
            },
        )
        .unwrap();
        assert_eq!(via(&g, &v), None);
        assert_eq!(via(&g, &low), Some(main));
    }
}

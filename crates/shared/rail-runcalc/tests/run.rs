//! 走行計算の受け入れ条件（05章 §9 AC-05-1〜5、F14a の FT-005）。
//!
//! trace: T-304, T-302, FT-005
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rail_runcalc::path::PowerSpan;
use rail_runcalc::*;
use rail_track::{DeadSection, Electrification, GaugeSet, Incompat};

fn emu(cars: u32) -> VehicleType {
    VehicleType {
        name: "試験用電車".into(),
        category: Category::Emu,
        max_speed_kmh: 120.0,
        cars,
        car_length_m: 20.0,
        empty_mass_t: 32.0 * cars as f64,
        capacity: 0,
        mass_per_pax_kg: 55.0,
        max_payload_t: 0.0,
        gamma: 0.08,
        resistance: Resistance::EMU,
        tunnel_factor: 1.7,
        traction: Some(Traction::Accel(PerfCurve::new(&[
            (0.0, 3.0),
            (35.0, 3.0),
            (50.0, 2.2),
            (70.0, 1.5),
            (90.0, 1.0),
            (120.0, 0.5),
        ]))),
        brake: PerfCurve::constant(4.0),
        emergency_decel_kmhps: 4.5,
        gauges: GaugeSet::NARROW,
        power: vec![Electrification::DC1500],
        diesel: false,
        dead_sections: vec![],
        tonnage: vec![],
        coupler: "電車".into(),
        height_m: 3.8,
        width_m: 2.95,
        axles: 4,
    }
}

fn loco() -> VehicleType {
    VehicleType {
        name: "試験用電気機関車".into(),
        category: Category::Loco,
        max_speed_kmh: 110.0,
        cars: 1,
        car_length_m: 18.0,
        empty_mass_t: 100.0,
        capacity: 0,
        mass_per_pax_kg: 55.0,
        max_payload_t: 0.0,
        gamma: 0.15,
        resistance: Resistance {
            a: 1.6,
            b: 0.035,
            c: 0.0004,
        },
        tunnel_factor: 1.7,
        traction: Some(Traction::Force(PerfCurve::new(&[
            (0.0, 330.0),
            (36.0, 330.0),
            (60.0, 204.0),
            (80.0, 153.0),
            (100.0, 122.0),
            (110.0, 111.0),
        ]))),
        brake: PerfCurve::constant(3.0),
        emergency_decel_kmhps: 4.0,
        gauges: GaugeSet::NARROW,
        power: vec![Electrification::DC1500],
        diesel: false,
        dead_sections: vec![],
        tonnage: vec![
            TonnageRating {
                grade_permil: 0.0,
                tonnes: 2000.0,
            },
            TonnageRating {
                grade_permil: 10.0,
                tonnes: 1300.0,
            },
            TonnageRating {
                grade_permil: 25.0,
                tonnes: 650.0,
            },
        ],
        coupler: "自連".into(),
        height_m: 3.8,
        width_m: 2.95,
        axles: 4,
    }
}

fn wagon() -> VehicleType {
    VehicleType {
        name: "試験用貨車".into(),
        category: Category::Wagon,
        max_speed_kmh: 95.0,
        cars: 1,
        car_length_m: 15.0,
        empty_mass_t: 20.0,
        capacity: 0,
        mass_per_pax_kg: 55.0,
        max_payload_t: 40.0,
        gamma: 0.05,
        resistance: Resistance {
            a: 1.2,
            b: 0.02,
            c: 0.0003,
        },
        tunnel_factor: 1.5,
        traction: None,
        brake: PerfCurve::constant(2.5),
        emergency_decel_kmhps: 3.5,
        gauges: GaugeSet::NARROW,
        power: vec![],
        diesel: false,
        dead_sections: vec![],
        tonnage: vec![],
        coupler: "自連".into(),
        height_m: 3.8,
        width_m: 2.95,
        axles: 4,
    }
}

/// 機関車1両＋貨車 n 両（各 load_t 積載）
fn freight(n: usize, load_t: f64) -> TrainDyn {
    let mut v = vec![(loco(), 0.0)];
    v.extend((0..n).map(|_| (wagon(), load_t)));
    TrainDyn::from_types(&v)
}

fn flat(len: f64) -> RunPath {
    RunPath::flat(len, Electrification::DC1500, GaugeSet::NARROW)
}

fn req(path: RunPath) -> RunRequest {
    RunRequest {
        path,
        stops: vec![],
        options: RunOptions::default(),
    }
}

fn limit(from_m: f64, to_m: f64, v_kmh: f64) -> SpeedLimit {
    SpeedLimit { from_m, to_m, v_kmh }
}

#[test]
fn ac_05_1_matches_analytic_solution() {
    // 平坦・一定加減速・抵抗なし：解析解との時刻誤差 < 0.5%
    let mut t = emu(4);
    t.traction = Some(Traction::Accel(PerfCurve::constant(3.0)));
    t.resistance = Resistance::ZERO;
    t.gamma = 0.0;
    let train = TrainDyn::from_types(&[(t, 0.0)]);
    for (d, vlim) in [(3000.0, 100.0), (500.0, 200.0)] {
        let mut r = req(flat(d));
        r.path.limits.push(limit(0.0, d, vlim));
        r.options.brake_margin = 1.0;
        let res = compute_run(&train, &r).unwrap();
        let (a1, a2) = (3.0 / 3.6, 4.0 / 3.6);
        let v = (vlim / 3.6f64).min(train.max_speed_kmh / 3.6);
        let d_acc = v * v / (2.0 * a1);
        let d_dec = v * v / (2.0 * a2);
        let expect = if d_acc + d_dec <= d {
            v / a1 + v / a2 + (d - d_acc - d_dec) / v
        } else {
            // 最高速度に届かない：三角形の速度曲線
            let vp = (2.0 * d * a1 * a2 / (a1 + a2)).sqrt();
            vp / a1 + vp / a2
        };
        let got = res.total_ms.unwrap() as f64 / 1000.0;
        let err = (got - expect).abs() / expect;
        assert!(
            err < 0.005,
            "{d} m：計算 {got:.3} s、解析解 {expect:.3} s、誤差 {err:.5}"
        );
        assert!(res.warnings.is_empty());
    }
}

/// 勾配・曲線・トンネル・制限のある経路
fn hilly(len: f64) -> RunPath {
    let mut p = flat(len);
    p.elevation = vec![
        (0.0, 0.0),
        (2000.0, 0.0),
        (4000.0, 30.0),
        (6000.0, 30.0),
        (7000.0, 5.0),
        (len, 5.0),
    ];
    p.curvature = vec![
        (2500.0, 0.0),
        (2560.0, 1.0 / 400.0),
        (2900.0, 1.0 / 400.0),
        (2960.0, 0.0),
    ];
    p.limits = vec![
        limit(2500.0, 2960.0, 75.0),
        limit(5000.0, 5100.0, 45.0),
        limit(6800.0, 7200.0, 60.0),
    ];
    p.tunnels = vec![(3000.0, 3800.0)];
    p
}

#[test]
fn ac_05_5_never_exceeds_limits_and_ac_05_4_is_deterministic() {
    let train = TrainDyn::from_types(&[(emu(6), 20.0)]);
    let mut r = req(hilly(9000.0));
    r.options.profile_step_m = r.options.ds_m; // 全点を出して調べる
    r.stops = vec![StopSpec {
        at_m: 4500.0,
        dwell_s: 30.0,
    }];
    let a = compute_run(&train, &r).unwrap();
    assert!(a.profile.len() > 8000);
    for p in &a.profile {
        assert!(
            p.v_kmh <= p.vmax_kmh + 1e-9,
            "{} m で {} > {}",
            p.s_m,
            p.v_kmh,
            p.vmax_kmh
        );
        assert!(p.v_kmh <= 120.0 + 1e-9);
    }
    // 停車位置では 0
    let at_stop = a.profile.iter().find(|p| p.s_m == 4500.0).unwrap();
    assert_eq!(at_stop.v_kmh, 0.0);
    // 同じ入力は同じ結果（シリアライズがバイト一致）
    let b = compute_run(&TrainDyn::from_types(&[(emu(6), 20.0)]), &r.clone()).unwrap();
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&b).unwrap()
    );
}

#[test]
fn ac_05_3_switch_limit_until_tail_clears() {
    // 列車長 200m、45 km/h の分岐器制限 [1000, 1100] は先頭位置で [1000, 1300]
    let train = TrainDyn::from_types(&[(emu(10), 0.0)]);
    assert_eq!(train.length_m, 200.0);
    let mut r = req(flat(3000.0));
    r.path.limits.push(limit(1000.0, 1100.0, 45.0));
    r.options.profile_step_m = 1.0;
    let res = compute_run(&train, &r).unwrap();
    let at = |s: f64| *res.profile.iter().find(|p| (p.s_m - s).abs() < 1e-6).unwrap();
    for s in [1000.0, 1100.0, 1200.0, 1300.0] {
        assert!((at(s).v_kmh - 45.0).abs() < 1e-6, "{s} m で {}", at(s).v_kmh);
        assert_eq!(at(s).vmax_kmh, 45.0);
    }
    // 後端が抜けたら加速する
    assert!(at(1301.0).vmax_kmh > 45.0);
    assert!(at(1320.0).v_kmh > 45.0);
    // 300m を 45 km/h で通る時間の理論値 24.0 s
    let dt = at(1300.0).t_s - at(1000.0).t_s;
    assert!((dt - 24.0).abs() / 24.0 < 0.005, "{dt}");
    assert_eq!(at(1150.0).phase, Phase::Cruise);
}

#[test]
fn ac_05_2_heavier_train_is_slower_on_grade_and_stalls() {
    // 25‰ の上り勾配 2km
    let mut p = flat(4000.0);
    p.elevation = vec![(0.0, 0.0), (1000.0, 0.0), (3000.0, 50.0), (4000.0, 50.0)];
    let light = compute_run(&freight(10, 10.0), &req(p.clone())).unwrap(); // 被牽引 300t
    let heavy = compute_run(&freight(20, 10.0), &req(p.clone())).unwrap(); // 600t
    let (tl, th) = (light.total_ms.unwrap(), heavy.total_ms.unwrap());
    assert!(th > tl, "{th} > {tl}");
    assert!((light.max_grade_permil - 25.0).abs() < 1e-6);
    // 牽引定数（25‰ で 650t）：600t は収まる、1800t は超える
    assert!(heavy.warnings.is_empty(), "{:?}", heavy.warnings);
    let stall = compute_run(&freight(30, 40.0), &req(p)).unwrap(); // 1800t：勾配の手前の勢いでも登り切れない
    assert!(stall.total_ms.is_none());
    assert!(matches!(
        stall.warnings[0],
        RunWarning::Tonnage { limit_t, .. } if (limit_t - 650.0).abs() < 1e-9
    ));
    let RunWarning::StallOnGrade { at_m, grade_permil } = stall.warnings[1] else {
        panic!("{:?}", stall.warnings)
    };
    assert!(
        (1000.0..3000.0).contains(&at_m) && grade_permil > 5.0,
        "{at_m} {grade_permil}"
    );
    assert!(stall.warnings[1].message_ja().contains("立ち往生"));
    // 立ち往生の手前までの運転曲線は残る
    assert!(stall.profile.last().unwrap().s_m <= at_m + 1e-6);
    assert_eq!(stall.sections[0].run_ms, None);
}

#[test]
fn stops_split_sections_and_add_dwell() {
    let train = TrainDyn::from_types(&[(emu(4), 0.0)]);
    let mut r = req(flat(6000.0));
    r.stops = vec![
        StopSpec {
            at_m: 2000.0,
            dwell_s: 30.0,
        },
        StopSpec {
            at_m: 4000.0,
            dwell_s: 20.5,
        },
    ];
    let res = compute_run(&train, &r).unwrap();
    let s = &res.sections;
    assert_eq!(s.len(), 3);
    assert_eq!((s[1].from_m, s[1].to_m), (2000.0, 4000.0));
    // 同じ長さの平坦な駅間は同じ時分
    assert_eq!(s[0].run_ms, s[1].run_ms);
    assert_eq!(s[1].run_ms, s[2].run_ms);
    let run = s[0].run_ms.unwrap();
    assert_eq!(s[0].depart_ms, Some(0));
    assert_eq!(s[1].depart_ms, Some(run + 30_000));
    assert_eq!(s[2].depart_ms, Some(2 * run + 50_500));
    assert_eq!(res.total_ms, Some(3 * run + 50_500));
    // 運転曲線の時刻も停車時間を含む
    assert!((res.profile.last().unwrap().t_s * 1000.0 - res.total_ms.unwrap() as f64).abs() < 1.0);
    // 停車位置の誤り
    r.stops = vec![StopSpec {
        at_m: 6000.0,
        dwell_s: 0.0,
    }];
    assert!(matches!(compute_run(&train, &r), Err(RunError::Stops(_))));
}

#[test]
fn curve_and_tunnel_resistance_slow_the_train() {
    // RUN-005：同じ縦断で曲線・トンネルがあると遅くなる（制限なし）
    let train = freight(20, 40.0);
    let base = flat(8000.0);
    let mut curved = base.clone();
    curved.curvature = vec![(1000.0, 1.0 / 300.0), (7000.0, 1.0 / 300.0)];
    let mut tunnel = base.clone();
    tunnel.tunnels = vec![(500.0, 7500.0)];
    let t = |p: RunPath| compute_run(&train, &req(p)).unwrap().total_ms.unwrap();
    let (b, c, u) = (t(base), t(curved), t(tunnel));
    assert!(c > b, "曲線 {c} > {b}");
    assert!(u > b, "トンネル {u} > {b}");
}

#[test]
fn incompatible_sections_are_rejected() {
    let train = freight(5, 0.0);
    // 非電化区間に電気機関車は入れない（AC-F06-4）
    let mut p = flat(3000.0);
    p.power = vec![
        PowerSpan {
            from_m: 0.0,
            to_m: 1000.0,
            electrification: Electrification::DC1500,
            gauges: GaugeSet::NARROW,
            dead: None,
        },
        PowerSpan {
            from_m: 1000.0,
            to_m: 3000.0,
            electrification: Electrification::None,
            gauges: GaugeSet::NARROW,
            dead: None,
        },
    ];
    let e = compute_run(&train, &req(p.clone())).unwrap_err();
    assert_eq!(
        e,
        RunError::Incompatible {
            at_m: 1000.0,
            reason: Incompat::Power
        }
    );
    assert_eq!(
        e.to_string(),
        "1000 m の所に入れません：電化方式に対応していません"
    );
    // 軌間
    p.power[1].electrification = Electrification::DC1500;
    p.power[1].gauges = GaugeSet::STANDARD;
    assert!(matches!(
        compute_run(&train, &req(p.clone())),
        Err(RunError::Incompatible {
            reason: Incompat::Gauge,
            ..
        })
    ));
    // デッドセクション：通過できない機関車は誤り、対応していれば惰行で通る
    p.power[1].gauges = GaugeSet::NARROW;
    p.power[1].to_m = 1100.0;
    p.power[1].dead = Some(DeadSection::DcAc);
    p.power.push(PowerSpan {
        from_m: 1100.0,
        to_m: 3000.0,
        electrification: Electrification::AC20K_50,
        gauges: GaugeSet::NARROW,
        dead: None,
    });
    assert!(matches!(
        compute_run(&train, &req(p.clone())),
        Err(RunError::Incompatible { .. })
    ));
    let mut ef = loco();
    ef.power = vec![Electrification::DC1500, Electrification::AC20K_50];
    ef.dead_sections = vec![DeadSection::DcAc];
    let mut list = vec![(ef, 0.0)];
    list.extend((0..5).map(|_| (wagon(), 0.0)));
    let ok = compute_run(&TrainDyn::from_types(&list), &req(p)).unwrap();
    assert!(ok.total_ms.is_some());
    assert!(ok
        .profile
        .iter()
        .any(|q| (1000.0..1100.0).contains(&q.s_m) && q.phase == Phase::Coast));
}

#[test]
fn ft_005_loco_hauling_1000t_golden() {
    // 機関車＋貨車25両（自重20t＋積荷20t）＝被牽引 1,000t、10km
    let train = freight(25, 20.0);
    assert!((train.hauled_t - 1000.0).abs() < 1e-9);
    let mut p = flat(10_000.0);
    p.elevation = vec![(0.0, 0.0), (4000.0, 0.0), (6000.0, 20.0), (10_000.0, 20.0)];
    p.curvature = vec![
        (7000.0, 0.0),
        (7050.0, 1.0 / 600.0),
        (7350.0, 1.0 / 600.0),
        (7400.0, 0.0),
    ];
    p.limits = vec![limit(7000.0, 7400.0, 80.0)];
    p.tunnels = vec![(8000.0, 8500.0)];
    let r = compute_run(&train, &req(p.clone())).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    // ゴールデン値（この値が変わったら、計算の変更として検査項目に記録する）
    assert_eq!(r.total_ms, Some(GOLDEN_FT005_MS), "{:?}", r.total_ms);
    let max = r.sections[0].max_kmh;
    assert!(max <= 95.0 + 1e-9 && max > 80.0, "{max}");
    // 重量を増やすと遅く、牽引定数（10‰で 1300t）を超えると警告
    let heavy = compute_run(&freight(25, 40.0), &req(p)).unwrap();
    assert!(heavy.total_ms.unwrap() > GOLDEN_FT005_MS);
    assert!(matches!(heavy.warnings[0], RunWarning::Tonnage { .. }));
}

/// FT-005 のゴールデン値 [ms]
const GOLDEN_FT005_MS: i64 = 472_759;

#[test]
#[ignore = "性能の目安（cargo test --release -- --ignored）"]
fn perf_100km() {
    let train = freight(25, 20.0);
    let mut p = flat(100_000.0);
    p.limits = vec![limit(0.0, 100_000.0, 95.0)];
    let t = std::time::Instant::now();
    let r = compute_run(&train, &req(p)).unwrap();
    eprintln!("100km：{:?}、{} ms", t.elapsed(), r.total_ms.unwrap());
}

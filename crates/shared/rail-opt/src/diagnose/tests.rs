use super::*;
use crate::global::tests::{busy_line, exhaustive, problem, random_small, solver, t, train};
use crate::global::{verify, Rng};
use rail_timetable::repair::RSection;

fn run(pb: &Problem) -> Diagnosis {
    run_with(pb, &[], &[])
}

fn run_with(pb: &Problem, hard: &[(i64, usize)], hint: &[i64]) -> Diagnosis {
    let hard = hard.iter().copied().collect();
    diagnose(
        pb,
        &hard,
        hint,
        solver(),
        DiagnoseLimits::default(),
        &CancelToken::new(),
    )
}

/// DES-06 §8 例題5：単線 A–B–C、401（A 10:00 発）と 402（B 10:02 発、A 行き）がどちらも時刻固定
fn example5() -> Problem {
    let mut a = train(401, 0, 1, t("10:00:00"), 270);
    let mut b = train(402, 1, 0, t("10:02:00"), 270);
    a.pinned = true;
    b.pinned = true;
    let mut pb = problem(3, 2, vec![a, b]);
    pb.stations[0].tracks = 1;
    pb.stations[2].tracks = 1;
    pb
}

fn find<'a>(c: &'a Contradiction, a: &Action) -> &'a Fix {
    c.fixes
        .iter()
        .find(|f| f.actions == std::slice::from_ref(a))
        .unwrap_or_else(|| panic!("{a:?} がない：{:#?}", c.fixes))
}

#[test]
fn shrink_finds_a_minimal_set() {
    // 3 と 11 と 12 がそろうとだめ
    let mut calls = 0;
    let all: Vec<i32> = (0..40).collect();
    let r = shrink(&all, &mut |v| {
        calls += 1;
        [3, 11, 12].iter().all(|x| v.contains(x))
    });
    assert_eq!(r, vec![3, 11, 12]);
    assert!(calls < 40, "{calls}");
    assert_eq!(shrink(&[7], &mut |v| v.contains(&7)), vec![7]);
}

/// 受け入れ条件（TC-OPT-015）：原因は 401 の固定・402 の固定・A–B 間が単線、の3つだけ。対策は
/// 402 の固定を外す（+3 分、J = 180）、401 の固定を外す（+7 分、J = 420）、信号場、複線化
#[test]
fn example5_reports_causes_and_fixes() {
    let d = run(&example5());
    assert!(!d.solvable && d.rest_ok == Some(true));
    assert_eq!(d.conflicts.len(), 1);
    let c = &d.conflicts[0];
    assert_eq!(c.trains, vec![401, 402]);
    assert_eq!(
        c.causes,
        vec![
            Cause::Pinned { train: 401 },
            Cause::Pinned { train: 402 },
            Cause::Single { section: 0 }
        ]
    );
    assert!(c.minimal);
    assert_eq!((c.section, c.at_ms), (Some(0), Some(t("10:02:00"))));
    let f = find(c, &Action::Unpin { train: 402 });
    assert_eq!(f.j, 180.0);
    assert_eq!(
        f.late,
        vec![Late {
            train: 402,
            station: Some(1),
            dep_ms: t("10:05:00"),
            dep_delay_ms: 180_000,
            end_delay_ms: 180_000
        }]
    );
    let f = find(c, &Action::Unpin { train: 401 });
    assert_eq!((f.j, f.late[0].dep_ms), (420.0, t("10:07:00")));
    let f = find(c, &Action::Double { section: 0 });
    assert!(f.j == 0.0 && f.late.is_empty());
    // 信号場は、固定のままでは待てないので、固定を1本外すのと合わせて。固定を外すだけより遅れが小さい
    let f = c
        .fixes
        .iter()
        .find(|f| matches!(f.actions[..], [Action::PassingLoop { .. }]))
        .unwrap();
    let Action::PassingLoop { section, at, unpin } = &f.actions[0] else {
        panic!()
    };
    assert!(*section == 0 && *at > 0.0 && *at < 1.0 && unpin.len() == 1);
    assert!(f.j < 180.0, "{f:?}");
    // 建設の要らない対策が先、その中では影響の小さい順
    assert_eq!(c.fixes[0].actions, vec![Action::Unpin { train: 402 }]);
    assert_eq!(c.fixes[1].actions, vec![Action::Unpin { train: 401 }]);
    assert!(c.fixes.iter().all(|f| f.solves_all == Some(true)));
}

#[test]
fn passing_loop_keeps_the_rest_of_the_problem() {
    let mut pb = problem(4, 2, vec![train(1, 0, 3, 0, 240), train(2, 3, 0, 0, 240)]);
    pb.main = vec![Some(10), Some(11), Some(12), Some(13)];
    pb.tracks = vec![(1, 1, 11), (1, 2, 12), (2, 1, 12), (2, 2, 11)];
    let q = with_loop(&pb, 1, 0.25);
    assert_eq!((q.stations.len(), q.sections.len(), q.main.len()), (5, 4, 5));
    assert_eq!(q.trains[0].run_ms, vec![240_000, 60_000, 180_000, 240_000]);
    assert_eq!(q.trains[1].run_ms, vec![240_000, 180_000, 60_000, 240_000]);
    assert_eq!(q.trains[1].stations, vec![4, 3, 2, 1, 0]);
    // 番線の固定は、同じ駅についていく
    for (id, at, track) in &q.tracks {
        let tr = q.trains.iter().find(|x| x.id == *id).unwrap();
        assert_eq!(q.main[tr.stations[*at]], Some(*track));
    }
}

#[test]
fn settings_are_named_and_loosened() {
    // 上下が B で交換するには 101 が 130 秒待つ。上限 60 秒では足りず、始発も動かせない
    let mut pb = problem(
        3,
        2,
        vec![
            train(101, 0, 2, t("10:00:00"), 270),
            train(102, 2, 0, t("10:02:00"), 270),
        ],
    );
    pb.params.max_wait_ms = 60_000;
    pb.params.allow_origin_delay = false;
    let d = run(&pb);
    let c = &d.conflicts[0];
    let ms = c
        .fixes
        .iter()
        .find_map(|f| match f.actions[..] {
            [Action::MaxWait { ms }] => Some(ms),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{c:#?}"));
    // 示した上限で解け、1つ前の刻みでは解けない
    assert!(ms > 60_000 && ms <= 180_000, "{ms}");
    let mut q = pb.clone();
    q.params.max_wait_ms = ms - WAIT_STEP_MS;
    assert!(!run(&q).solvable);
    q.params.max_wait_ms = ms;
    assert!(run(&q).solvable);

    // 運転停車も始発の繰下げもだめ
    pb.params.max_wait_ms = 600_000;
    pb.params.allow_new_stops = false;
    let d = run(&pb);
    let c = &d.conflicts[0];
    assert!(c.causes.contains(&Cause::NoNewStops) && c.causes.contains(&Cause::NoOriginDelay));
    find(c, &Action::AllowNewStops);
    find(c, &Action::AllowOriginDelay);
}

/// 番線：交換駅が1線しかない、番線の固定が重なる
#[test]
fn station_tracks_and_track_pins() {
    let mut a = train(1, 0, 2, t("10:00:00"), 300);
    let mut b = train(2, 2, 0, t("10:00:00"), 300);
    a.dwell_ms[1] = Some(120_000);
    b.dwell_ms[1] = Some(120_000);
    a.pinned = true;
    b.pinned = true;
    // B で両方が 10:05〜10:07 に止まる。2線なら解ける
    let mut pb = problem(3, 2, vec![a, b]);
    assert!(run(&pb).solvable);
    pb.stations[1].tracks = 1;
    let d = run(&pb);
    let c = &d.conflicts[0];
    assert_eq!(c.at_ms, Some(t("10:05:00")));
    assert!(c.causes.contains(&Cause::Tracks { station: 1 }));
    find(c, &Action::AddTracks { station: 1, count: 1 });
    // 2線あっても、同じ番線に固定していればだめ
    pb.stations[1].tracks = 2;
    pb.tracks = vec![(1, 1, 7), (2, 1, 7)];
    let d = run_with(&pb, &[(1, 1), (2, 1)], &[]);
    let c = &d.conflicts[0];
    assert_eq!(c.at_ms, Some(t("10:05:00")));
    assert!(
        c.causes.contains(&Cause::TrackPinned { train: 1, at: 1 }),
        "{c:?}"
    );
    let f = find(c, &Action::UnpinTrack { train: 2, at: 1 });
    assert_eq!(f.j, 0.0);
}

/// 乱数の小さい問題：「解なし」と言ったものは全探索でも解がなく、原因は1つでもゆるめれば解ける
fn check_random(seeds: std::ops::Range<u64>) {
    let (mut found, mut pinned, mut combos) = (0, 0, 0);
    for seed in seeds {
        let mut r = Rng(seed ^ 0x5a5a);
        let mut pb = random_small(seed);
        for x in &mut pb.trains {
            x.pinned = r.below(3) == 0;
        }
        for s in &mut pb.stations {
            s.tracks = 1 + r.below(2) as u8;
        }
        pb.params.max_wait_ms = [60_000, 300_000, 600_000][r.below(3)];
        pb.params.allow_new_stops = r.below(3) > 0;
        pb.params.allow_origin_delay = r.below(3) > 0;
        let want = exhaustive(&pb);
        let hard = BTreeSet::new();
        let cancel = CancelToken::new();
        let d = diagnose(&pb, &hard, &[], solver(), DiagnoseLimits::default(), &cancel);
        if want.is_some() {
            assert!(d.solvable, "seed {seed}：全探索では解ける {d:?}");
            continue;
        }
        let mut doc = Doctor {
            pb: &pb,
            hard: &hard,
            solver: solver(),
            limits: DiagnoseLimits::default(),
            cancel: &cancel,
            t0: Instant::now(),
            checks: 0,
            unsure: false,
        };
        for c in &d.conflicts {
            found += 1;
            pinned += usize::from(c.causes.iter().any(|x| matches!(x, Cause::Pinned { .. })));
            assert!(c.minimal, "seed {seed}");
            let sub = only(&pb, &c.trains);
            assert!(exhaustive(&sub).is_none(), "seed {seed}：{c:?}");
            for x in &c.trains {
                let less: Vec<i64> = c.trains.iter().copied().filter(|y| y != x).collect();
                assert_eq!(doc.feasible(&only(&pb, &less)), Some(true), "seed {seed}");
            }
            let all = doc.causes(&sub);
            let others: Vec<Cause> = all.iter().filter(|x| !c.causes.contains(x)).copied().collect();
            assert!(
                doc.bad(&doc.relaxed(&sub, &others)),
                "seed {seed}：原因だけで解がない"
            );
            for x in &c.causes {
                // ほかの制約をなくしておけば、どれか1つをゆるめるだけで解ける＝余分な原因がない
                let mut v = others.clone();
                v.push(*x);
                assert_eq!(
                    doc.feasible(&doc.relaxed(&sub, &v)),
                    Some(true),
                    "seed {seed}：{x:?}"
                );
            }
            // 出した対策は、どれも本当に解ける（単線だけの問題は、全探索とは別の検査でも確かめる）
            assert!(!c.fixes.is_empty(), "seed {seed}：{c:?}");
            for f in &c.fixes {
                combos += usize::from(f.actions.len() > 1);
                let q = doc.apply_all(&sub, &f.actions);
                let s = doc.best(&q).unwrap();
                assert!((s.j - f.j).abs() < 1e-6, "seed {seed}：{f:?}");
                if q.sections.iter().all(|s| s.single) {
                    assert!(verify(&q, &s).is_empty(), "seed {seed}");
                }
            }
        }
    }
    println!("矛盾 {found} 件（固定を含む {pinned} 件）、組み合わせた対策 {combos} 件");
    assert!(found >= 30 && pinned >= 10, "{found} {pinned}");
}

#[test]
fn random_contradictions_are_minimal() {
    check_random(0..120);
}

/// 計測を兼ねた大きい版：`cargo test --release -p rail-opt --lib diagnose -- --ignored --nocapture`
#[test]
#[ignore]
fn random_contradictions_are_minimal_1500() {
    check_random(0..1_500);
}

/// 列車の多い路線でも、関係のない列車を除いた組を短い時間で見つける。別々の矛盾も分けて出す
#[test]
fn big_line_with_two_contradictions() {
    let mut pb = busy_line(300, 3, None);
    let base = 9_000;
    for (k, (from, dep)) in [(20usize, "10:00:00"), (60, "15:00:00")].into_iter().enumerate() {
        let k = k as i64 * 10;
        let mut a = train(base + k, from, from + 1, t(dep), 270);
        let mut b = train(base + k + 1, from + 1, from, t(dep) + 120_000, 270);
        a.pinned = true;
        b.pinned = true;
        pb.trains.extend([a, b]);
    }
    let t0 = Instant::now();
    let d = run(&pb);
    println!(
        "{} 件、検査 {} 回、{:?}、残り {:?}",
        d.conflicts.len(),
        d.checks,
        t0.elapsed(),
        d.rest_ok
    );
    let ids: Vec<_> = d.conflicts.iter().map(|c| c.trains.clone()).collect();
    assert_eq!(ids[..2], [vec![9_000, 9_001], vec![9_010, 9_011]]);
    assert_eq!(d.conflicts[0].causes.len(), 3);
    // 1つ目の対策だけでは、2つ目の矛盾が残る
    assert_ne!(d.conflicts[0].fixes[0].solves_all, Some(true));
    assert!(t0.elapsed().as_secs_f64() < DiagnoseLimits::default().time_limit_s + 5.0);
}

#[test]
fn cancel_and_time_limit_stop_early() {
    let c = CancelToken::new();
    c.cancel();
    let hard = BTreeSet::new();
    let d = diagnose(&example5(), &hard, &[], solver(), DiagnoseLimits::default(), &c);
    assert!(d.conflicts.is_empty() && !d.solvable && d.checks == 0);
    let lim = DiagnoseLimits {
        time_limit_s: 0.0,
        ..DiagnoseLimits::default()
    };
    let d = diagnose(&example5(), &hard, &[], solver(), lim, &CancelToken::new());
    assert!(d.conflicts.is_empty() && !d.solvable);
    for bad_lim in [
        DiagnoseLimits {
            time_limit_s: f64::NAN,
            ..DiagnoseLimits::default()
        },
        DiagnoseLimits {
            time_limit_s: -1.0,
            ..DiagnoseLimits::default()
        },
        DiagnoseLimits {
            time_limit_s: 0.0,
            check_s: f64::NAN,
            ..DiagnoseLimits::default()
        },
    ] {
        let d = diagnose(&example5(), &hard, &[], solver(), bad_lim, &CancelToken::new());
        assert!(d.conflicts.is_empty() && !d.solvable && d.checks == 0);
    }
}

/// 信号場と待機上限の組み合わせでも、待機上限は 120 分ではなく最小の値に絞られる
#[test]
fn passing_loop_with_max_wait_minimizes_wait() {
    let mut a = train(1, 0, 1, t("10:00:00"), 600);
    let mut b = train(2, 0, 1, t("10:06:00"), 600);
    let c = train(3, 1, 0, t("09:59:00"), 600);
    a.pinned = true;
    b.pinned = true;
    let mut pb = problem(2, 2, vec![a, b, c]);
    pb.params.allow_origin_delay = false;
    pb.params.max_wait_ms = 30_000;
    let hard = BTreeSet::new();
    let cancel = CancelToken::new();
    let mut doc = Doctor {
        pb: &pb,
        hard: &hard,
        solver: solver(),
        limits: DiagnoseLimits::default(),
        cancel: &cancel,
        t0: Instant::now(),
        checks: 0,
        unsure: false,
    };
    let fixes = doc.carry_out(&pb, &[Cause::MaxWait, Cause::Single { section: 0 }]);
    let lp = fixes
        .iter()
        .find(|f| f.actions.iter().any(|x| matches!(x, Action::PassingLoop { .. })))
        .unwrap_or_else(|| panic!("信号場の対策がない：{fixes:#?}"));
    let ms = lp
        .actions
        .iter()
        .find_map(|x| match x {
            Action::MaxWait { ms } => Some(*ms),
            _ => None,
        })
        .unwrap_or_else(|| panic!("MaxWait がない：{lp:#?}"));
    assert!(ms > 30_000 && ms < 900_000, "最小化されていない待機上限：{ms}");
    let mut less = lp.actions.clone();
    for x in &mut less {
        if let Action::MaxWait { ms: m } = x {
            *m = ms - WAIT_STEP_MS;
        }
    }
    assert_eq!(doc.feasible(&doc.apply_all(&pb, &less)), Some(false));
    assert_eq!(doc.feasible(&doc.apply_all(&pb, &lp.actions)), Some(true));
}

/// 通過本線（pb.main）が原因で駅の着発線不足になったとき、AddTracks の対策が正しく出る
#[test]
fn add_tracks_clears_main_for_passing_trains() {
    let mut a = train(1, 0, 2, t("10:00:00"), 300);
    let mut b = train(2, 2, 0, t("10:00:00"), 300);
    a.pinned = true;
    b.pinned = true;
    let mut pb = problem(3, 2, vec![a, b]);
    pb.sections = vec![RSection { single: false }; 2];
    pb.main = vec![None, Some(10), None];
    let d = run(&pb);
    assert_eq!(d.conflicts.len(), 1);
    let c = &d.conflicts[0];
    assert!(c.causes.contains(&Cause::Tracks { station: 1 }), "{c:?}");
    let f = find(c, &Action::AddTracks { station: 1, count: 1 });
    assert_eq!(f.j, 0.0);
}

/// 複線化で発車は定刻のまま終着到着だけ遅れる場合でも、late に記録される
#[test]
fn arrival_only_delay_is_reported_in_late() {
    let mut slow = train(1, 0, 1, t("10:00:00"), 600);
    let fast = train(2, 0, 1, t("10:02:00"), 240);
    slow.pinned = true;
    let mut pb = problem(2, 2, vec![slow, fast]);
    pb.params.allow_origin_delay = false;
    let d = run(&pb);
    assert_eq!(d.conflicts.len(), 1);
    let f = find(&d.conflicts[0], &Action::Double { section: 0 });
    assert!(f.j > 0.0);
    assert_eq!(f.late.len(), 1, "{f:?}");
    assert_eq!(f.late[0].train, 2);
    assert_eq!(f.late[0].dep_delay_ms, 0);
    assert!(f.late[0].end_delay_ms > 0);
}

/// 列車の多い路線でも、駅容量の固定矛盾を駅間重複なしで検出できる
#[test]
fn station_overlap_is_found_on_big_line() {
    let mut pb = busy_line(100, 11, None);
    pb.stations[40].tracks = 1;
    let mut a = train(9_100, 39, 41, t("23:30:00"), 300);
    let mut b = train(9_101, 41, 39, t("23:30:00"), 300);
    a.dwell_ms[1] = Some(120_000);
    b.dwell_ms[1] = Some(120_000);
    a.pinned = true;
    b.pinned = true;
    pb.trains.extend([a, b]);
    let d = run(&pb);
    assert!(
        d.conflicts.iter().any(|c| c.trains == vec![9_100, 9_101]),
        "{:?}",
        d.conflicts
    );
}

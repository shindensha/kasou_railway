use super::*;
use crate::{CpSatSolver, HighsSolver};
use rail_timetable::parse_hms;

pub(crate) fn t(s: &str) -> TimeMs {
    parse_hms(s).unwrap()
}

pub(crate) fn problem(n: usize, tracks: u8, trains: Vec<RTrain>) -> Problem {
    Problem {
        stations: (0..n).map(|i| RStation { id: i as i64, tracks }).collect(),
        sections: vec![RSection { single: true }; n - 1],
        trains,
        params: RepairParams::default(),
        main: Vec::new(),
        tracks: Vec::new(),
    }
}

/// 駅 `from` から `to` まで、駅間 `run` 秒・全駅通過
pub(crate) fn train(id: i64, from: usize, to: usize, dep: TimeMs, run: i64) -> RTrain {
    let down = to > from;
    let stations: Vec<usize> = if down {
        (from..=to).collect()
    } else {
        (to..=from).rev().collect()
    };
    let n = stations.len();
    RTrain {
        id,
        weight: 1.0,
        down,
        stations,
        dep_ms: dep,
        run_ms: vec![run * 1000; n - 1],
        dwell_ms: vec![None; n],
        pinned: false,
    }
}

/// 時間で止めない（毎回同じ結果になる）制限
fn fixed_rounds() -> GlobalLimits {
    GlobalLimits {
        time_limit_s: None,
        max_rounds: 3_000,
        stall_rounds: 1_000,
        ..GlobalLimits::default()
    }
}

/// 使うソルバ。環境変数 KASOU_ORTOOLS_SIDECAR にサイドカーの場所があれば CP-SAT、なければ HiGHS。
/// 同じテストを両方で通す（AC-02-5）
pub(crate) fn solver() -> &'static dyn MilpSolver {
    static S: std::sync::OnceLock<Box<dyn MilpSolver>> = std::sync::OnceLock::new();
    S.get_or_init(|| match std::env::var_os("KASOU_ORTOOLS_SIDECAR") {
        Some(p) => Box::new(CpSatSolver::new(p)),
        None => Box::new(HighsSolver),
    })
    .as_ref()
}

fn solve(pb: &Problem) -> GlobalResult {
    optimize(pb, solver(), fixed_rounds(), &CancelToken::new(), &mut |_| {})
}

fn example2() -> Problem {
    problem(
        4,
        2,
        vec![
            train(101, 0, 3, t("10:00:00"), 270),
            train(103, 0, 3, t("10:12:00"), 270),
            train(102, 3, 0, t("10:05:00"), 270),
            train(104, 3, 0, t("10:12:00"), 270),
        ],
    )
}

/// 駅間ごとの通過順の全組合せで、駅の容量も守る最も小さい J（小さい問題の答え合わせ）
pub(crate) fn exhaustive(pb: &Problem) -> Option<f64> {
    let users: Vec<Vec<i64>> = (0..pb.sections.len())
        .map(|s| {
            pb.trains
                .iter()
                .filter(|t| t.secs().contains(&s))
                .map(|t| t.id)
                .collect()
        })
        .collect();
    fn perms(v: &[i64]) -> Vec<Vec<i64>> {
        if v.len() <= 1 {
            return vec![v.to_vec()];
        }
        (0..v.len())
            .flat_map(|i| {
                let mut r = v.to_vec();
                let x = r.remove(i);
                perms(&r).into_iter().map(move |mut p| {
                    p.insert(0, x);
                    p
                })
            })
            .collect()
    }
    fn go(pb: &Problem, all: &[Vec<Vec<i64>>], s: usize, ds: &mut Vec<Decision>, best: &mut Option<f64>) {
        if s == all.len() {
            if let Some(r) = schedule(&pb.stations, &pb.sections, &pb.trains, ds, &pb.params) {
                if best.is_none_or(|b| r.j < b) && verify(pb, &r).is_empty() {
                    *best = Some(r.j);
                }
            }
            return;
        }
        for p in &all[s] {
            let len = ds.len();
            for i in 0..p.len() {
                for j in i + 1..p.len() {
                    ds.push(Decision {
                        section: s,
                        first: p[i],
                        second: p[j],
                    });
                }
            }
            go(pb, all, s + 1, ds, best);
            ds.truncate(len);
        }
    }
    let all: Vec<Vec<Vec<i64>>> = users.iter().map(|u| perms(u)).collect();
    let mut best = None;
    go(pb, &all, 0, &mut Vec::new(), &mut best);
    best
}

/// 例題1・2：始発の繰下げを使わなければ、例題1は局所修復（設計の表）と同じ J = 213 が最適。使えば、
/// 遅れは同じ 170 秒のまま、101 が A で 70 秒待って B での停車を短くする案（J = 206）の方が良い
#[test]
fn examples_1_and_2_are_proven_optimal() {
    let mut pb = problem(
        3,
        2,
        vec![
            train(101, 0, 2, t("10:00:00"), 270),
            train(102, 2, 0, t("10:02:00"), 270),
        ],
    );
    let r = solve(&pb);
    assert_eq!(r.status, GlobalStatus::Optimal);
    let s = r.best.unwrap();
    assert!((s.j - 206.0).abs() < 1e-6, "{}", s.j);
    assert_eq!(s.times[&101].dep[0], Some(t("10:01:10")));
    assert_eq!(s.delay_ms[&101], 170_000);
    pb.params.allow_origin_delay = false;
    let r = solve(&pb);
    assert_eq!(r.status, GlobalStatus::Optimal);
    assert!((r.best.unwrap().j - 213.0).abs() < 1e-6);

    let pb = example2();
    let r = solve(&pb);
    assert_eq!(r.status, GlobalStatus::Optimal);
    let s = r.best.unwrap();
    assert!(verify(&pb, &s).is_empty());
    // 局所修復（遅れの合計 620 秒）より良い
    let local = exhaustive(&pb).unwrap();
    println!("例題2：局所 J = {local}、全体 J = {}、遅れ {:?}", s.j, s.delay_ms);
    assert!(s.j < local && s.delay_ms.values().sum::<i64>() < 620_000);
}

/// 例題3（複線の追越し）：急行優先は 201 が待避（始発を動かさなければ設計の表と同じ J = 273。始発で待つ案も
/// 比べると、Q での停車が短くなって J = 265）、先着優先は続行（J = 120）
#[test]
fn example_3_overtake_on_double_track() {
    let mut local = train(201, 0, 2, t("10:00:00"), 0);
    local.run_ms = vec![240_000, 600_000];
    local.dwell_ms = vec![None, Some(30_000), None];
    let mut express = train(1001, 0, 2, t("10:04:00"), 0);
    express.run_ms = vec![180_000, 420_000];
    express.weight = 3.0;
    let mut pb = problem(3, 4, vec![local, express]);
    pb.sections = vec![RSection { single: false }; 2];
    let r = solve(&pb);
    assert_eq!(r.status, GlobalStatus::Optimal);
    assert!((r.best.as_ref().unwrap().j - 265.0).abs() < 1e-6, "{:?}", r.best);
    assert_eq!(r.best.unwrap().delay_ms[&201], 240_000);
    pb.params.allow_origin_delay = false;
    let r = solve(&pb);
    assert!((r.best.as_ref().unwrap().j - 273.0).abs() < 1e-6, "{:?}", r.best);
    pb.params.allow_origin_delay = true;
    pb.params.policy = Policy::FirstCome;
    let r = solve(&pb);
    assert!((r.best.as_ref().unwrap().j - 120.0).abs() < 1e-6, "{:?}", r.best);
}

/// 例題5：時刻固定どうしの対向は、解がないと示す
#[test]
fn example_5_is_infeasible() {
    let mut a = train(401, 0, 1, t("10:00:00"), 270);
    let mut b = train(402, 1, 0, t("10:02:00"), 270);
    a.pinned = true;
    b.pinned = true;
    let r = solve(&problem(3, 2, vec![a.clone(), b.clone()]));
    assert_eq!(r.status, GlobalStatus::Infeasible);
    assert!(r.best.is_none() && !r.unplaced.is_empty());
    b.pinned = false;
    let r = solve(&problem(3, 2, vec![a, b]));
    // 402 が B で 10:05:00 発（+3 分）
    assert_eq!(r.best.unwrap().delay_ms[&402], 180_000);
}

pub(crate) fn random_small(seed: u64) -> Problem {
    let mut r = Rng(seed);
    let n = 3 + r.below(2);
    let m = 2 + r.below(3);
    let trains = (0..m)
        .map(|i| {
            let down = r.below(2) == 0;
            let (from, to) = if down { (0, n - 1) } else { (n - 1, 0) };
            let mut x = train(
                i as i64 + 1,
                from,
                to,
                t("10:00:00") + 15_000 * r.below(60) as i64,
                120 + 15 * r.below(12) as i64,
            );
            for k in 1..n - 1 {
                if r.below(2) == 0 {
                    x.dwell_ms[k] = Some(30_000 * (1 + r.below(3) as i64));
                }
            }
            x.weight = [1.0, 1.0, 2.0, 3.0][r.below(4)];
            x
        })
        .collect();
    problem(n, if r.below(4) == 0 { 3 } else { 2 }, trains)
}

/// 小さい乱数の問題で、全探索の最適値と一致する（TC-OPT-002-02 の縮小版。全 1,000 件は ignored）
fn compare_with_exhaustive(seeds: std::ops::Range<u64>) {
    let mut conflicts = 0;
    let (mut proven, mut better) = (0, 0);
    for seed in seeds {
        let pb = random_small(seed);
        let r = solve(&pb);
        let want = exhaustive(&pb);
        match (&r.best, want) {
            (Some(s), Some(w)) => {
                // 全探索は、通過順ごとに最早の時刻だけを試す。駅の容量や始発での待ち方しだいで、
                // 最適化の方が良くなることはあっても、悪くなることはない
                assert!(s.j <= w + 1e-6, "seed {seed}: {} と {w}（{:?}）", s.j, r.status);
                better += usize::from(s.j < w - 1e-6);
                proven += usize::from(r.status == GlobalStatus::Optimal);
                conflicts += usize::from(w > 0.0);
            }
            (_, None) => {}
            (a, b) => panic!("seed {seed}: {a:?} と {b:?}"),
        }
    }
    assert!(conflicts > 0);
    println!("遅れのある問題 {conflicts} 件、最適と示した問題 {proven} 件、全探索より良い問題 {better} 件");
}

#[test]
fn matches_exhaustive_search_on_small_cases() {
    compare_with_exhaustive(0..60);
}

#[test]
#[ignore]
fn matches_exhaustive_search_on_1000_cases() {
    compare_with_exhaustive(0..1000);
}

/// 駅の容量：2線の駅に3本は入れない。番線の固定どうしも重ならない
#[test]
fn station_capacity_is_respected() {
    // 下り2本と上り1本が B に集まる（DES-06 例題5のデッドロックの例）
    let pb = problem(
        3,
        2,
        vec![
            train(1, 0, 2, t("10:00:00"), 270),
            train(2, 0, 2, t("10:05:00"), 270),
            train(3, 2, 0, t("10:02:00"), 270),
        ],
    );
    let r = solve(&pb);
    let s = r.best.unwrap();
    assert!(verify(&pb, &s).is_empty());
    assert!(s.j <= exhaustive(&pb).unwrap() + 1e-6);

    // 交換する2本の番線を同じ番線に固定すると、B では交換できない
    let mut pb = problem(
        3,
        2,
        vec![
            train(101, 0, 2, t("10:00:00"), 270),
            train(102, 2, 0, t("10:02:00"), 270),
        ],
    );
    let free = solve(&pb).best.unwrap();
    pb.tracks = vec![(101, 1, 7), (102, 1, 7)];
    assert!(!station_overloads(&pb, &free).is_empty());
    let pinned = solve(&pb).best.unwrap();
    assert!(verify(&pb, &pinned).is_empty());
    assert!(pinned.j > free.j, "{} {}", pinned.j, free.j);
}

/// 設定（T-505）を変えると解が変わる
#[test]
fn settings_change_the_solution() {
    let base = problem(
        3,
        2,
        vec![
            train(101, 0, 2, t("10:00:00"), 270),
            train(102, 2, 0, t("10:02:00"), 270),
        ],
    );
    let delays = |pb: &Problem| -> Vec<i64> {
        solve(pb)
            .best
            .map_or_else(Vec::new, |s| s.delay_ms.values().map(|d| d / 1000).collect())
    };
    assert_eq!(delays(&base), vec![170, 0]);
    // 時刻固定（自動調整の禁止も同じ扱い）：101 を固定すると 102 が待つ
    let mut pb = base.clone();
    pb.trains[0].pinned = true;
    let d = delays(&pb);
    assert!(d[0] == 0 && d[1] > 0, "{d:?}");
    // 急行優先：102 より 101 の重みが大きければ 102 が待つ
    let mut pb = base.clone();
    pb.trains[0].weight = 5.0;
    let d = delays(&pb);
    assert!(d[0] == 0 && d[1] > 0, "{d:?}");
    // 遅れの合計を最小に：重みを見ない
    pb.params.policy = Policy::MinDelay;
    assert_eq!(delays(&pb), vec![170, 0]);
    // 待機の上限 60 秒：待てないので、始発の繰下げもできず解なし
    let mut pb = base.clone();
    pb.params.max_wait_ms = 60_000;
    assert_eq!(solve(&pb).status, GlobalStatus::Infeasible);
    // 運転停車の禁止：始発の繰下げだけで解く
    let mut pb = base.clone();
    pb.params.allow_new_stops = false;
    let s = solve(&pb).best.unwrap();
    assert!(s.times.values().all(|x| x.new_stops.is_empty()));
    assert!(s.j > 213.0);
    // 始発の繰下げも禁止：解なし
    pb.params.allow_origin_delay = false;
    assert_eq!(solve(&pb).status, GlobalStatus::Infeasible);
    // 番線の変更の禁止：単線で急行に抜かれる待避ができない
    let mut slow = train(1, 0, 3, t("10:00:00"), 300);
    slow.dwell_ms[1] = Some(60_000);
    let mut fast = train(2, 0, 3, t("10:06:00"), 150);
    fast.weight = 5.0;
    let mut pb = problem(4, 2, vec![slow, fast]);
    let s = solve(&pb).best.unwrap();
    assert_eq!(s.times[&1].refuge, vec![1]);
    pb.params.allow_track_change = false;
    pb.params.allow_new_stops = false;
    let s2 = solve(&pb).best.unwrap();
    assert!(s2.times[&1].refuge.is_empty() && s2.j > s.j);
    // 先着列車優先：追越しをしない
    pb.params = RepairParams {
        policy: Policy::FirstCome,
        ..RepairParams::default()
    };
    let s3 = solve(&pb).best.unwrap();
    assert!(s3.times[&1].refuge.is_empty() && s3.delay_ms[&1] == 0);
}

/// M規模（16章：本線 300 km・80 駅・1日 2,000 列車）：複線を上下2本の線路（画面と同じく別の路線）と
/// して並べる。前の 80 駅が下り線、後ろの 80 駅が上り線（間の駅間は使わない）
fn m_scale() -> Problem {
    let mut down = busy_line(1_000, 11, Some(true));
    let up = busy_line(1_000, 12, Some(false));
    for mut x in up.trains {
        x.id += 1_000;
        x.stations.iter_mut().for_each(|s| *s += 80);
        down.trains.push(x);
    }
    for mut s in up.stations {
        s.id += 80;
        down.stations.push(s);
    }
    down.sections = vec![RSection { single: true }; 159];
    down
}

/// 80 駅の線路1本を、短い区間を走る `trains` 本が使う（`dir` がなければ上下が混ざる単線）
pub(crate) fn busy_line(trains: usize, seed: u64, dir: Option<bool>) -> Problem {
    let mut r = Rng(seed);
    let list = (0..trains)
        .map(|i| {
            let len = 6 + r.below(5);
            let from = r.below(80 - len);
            let (a, b) = if dir.unwrap_or(r.below(2) == 0) {
                (from, from + len)
            } else {
                (from + len, from)
            };
            let mut x = train(
                i as i64 + 1,
                a,
                b,
                15_000 * r.below(4 * 60 * 23) as i64,
                120 + 15 * r.below(5) as i64,
            );
            for d in &mut x.dwell_ms[1..len] {
                if r.below(2) == 0 {
                    *d = Some(30_000);
                }
            }
            x.weight = [1.0, 1.0, 1.0, 3.0][r.below(4)];
            x
        })
        .collect();
    let mut pb = problem(80, 2, list);
    for (i, s) in pb.stations.iter_mut().enumerate() {
        s.tracks = if i % 5 == 0 { 3 } else { 2 };
    }
    pb
}

/// 時間の上限を守り、暫定解を順に良くしながら知らせ、中断すればそこまでの解を返す（AC-06-6）
#[test]
fn time_limit_progress_and_cancel() {
    let pb = busy_line(200, 7, None);
    let mut seen: Vec<Incumbent> = Vec::new();
    let lim = GlobalLimits {
        time_limit_s: Some(1.5),
        stall_rounds: u64::MAX,
        ..GlobalLimits::default()
    };
    let t0 = Instant::now();
    let r = optimize(&pb, solver(), lim, &CancelToken::new(), &mut |x| seen.push(x));
    assert!(t0.elapsed().as_secs_f64() < 1.5 + 2.0, "{:?}", t0.elapsed());
    assert_eq!(r.status, GlobalStatus::Feasible);
    assert!(verify(&pb, r.best.as_ref().unwrap()).is_empty());
    assert!(seen.len() > 1);
    assert!(seen
        .windows(2)
        .all(|w| w[1].unplaced < w[0].unplaced || (w[1].unplaced == w[0].unplaced && w[1].j <= w[0].j)));
    // 途中で中断
    let c = CancelToken::new();
    let c2 = c.clone();
    let lim = GlobalLimits {
        time_limit_s: Some(60.0),
        ..lim
    };
    let t0 = Instant::now();
    let r = optimize(&pb, solver(), lim, &c, &mut |x| {
        if x.unplaced == 0 {
            c2.cancel();
        }
    });
    assert!(r.cancelled && r.best.is_some());
    assert!(t0.elapsed().as_secs_f64() < 20.0);
}

/// 時間で止めなければ、同じシードで同じ結果になる（DES-06 §6.3）
#[test]
fn deterministic_with_round_limit() {
    let pb = busy_line(60, 7, None);
    let lim = GlobalLimits {
        max_rounds: 800,
        ..fixed_rounds()
    };
    let run = |l: GlobalLimits| optimize(&pb, solver(), l, &CancelToken::new(), &mut |_| {}).best;
    assert_eq!(run(lim), run(lim));
}

/// M規模で 30 秒以内に実行可能解（T-506 の受け入れ条件、PF-06）。
/// `cargo test --release -p rail-opt m_scale_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn m_scale_bench() {
    let pb = m_scale();
    let mut first = None;
    let t0 = Instant::now();
    let r = optimize(
        &pb,
        solver(),
        GlobalLimits::default(),
        &CancelToken::new(),
        &mut |x| {
            if x.unplaced == 0 && first.is_none() {
                first = Some(x);
            }
        },
    );
    let s = r.best.as_ref();
    println!(
        "最初の実行可能解 {first:?}\n終了 {:.1} s：{:?}、反復 {}、MILP {}、J {:?}、入らない {}",
        t0.elapsed().as_secs_f64(),
        r.status,
        r.rounds,
        r.milps,
        s.map(|s| s.j),
        r.unplaced.len()
    );
    assert!(t0.elapsed().as_secs_f64() <= 32.0);
    assert!(verify(&pb, s.unwrap()).is_empty());
}

/// 複線の部分 MILP で「動かさない列車」がいるとき、逆向きは邪魔せず、同向きは follow_ms を守る
#[test]
fn sub_milp_respects_double_track_rest_trains() {
    let lead = train(1, 0, 1, t("10:00:00"), 360);
    let opp = train(2, 1, 0, t("10:00:00"), 360);
    let follow = train(3, 0, 1, t("10:02:00"), 240);
    let mut pb = problem(2, 2, vec![lead, opp, follow]);
    pb.sections = vec![RSection { single: false }];
    pb.params.allow_origin_delay = false;
    let ix = Index::new(&pb);
    let mut rest = State::new(&pb, &ix);
    rest.place(
        0,
        Path {
            enter: vec![t("10:00:00")],
            exit: vec![t("10:06:00")],
            new_stops: Vec::new(),
            refuge: Vec::new(),
            cost: 0.0,
        },
    );
    rest.place(
        1,
        Path {
            enter: vec![t("10:00:00")],
            exit: vec![t("10:06:00")],
            new_stops: Vec::new(),
            refuge: Vec::new(),
            cost: 0.0,
        },
    );
    let free = [2usize];
    let sub = Sub {
        pb: &pb,
        ix: &ix,
        rest: &rest,
        free: &free,
        ub: f64::INFINITY,
    };
    let Milp::Better { paths, .. } = sub.solve(solver(), SolveLimits::default(), 100, &CancelToken::new())
    else {
        panic!("複線の動かさない列車に対して解けるはず");
    };
    let p = &paths[0].1;
    assert_eq!(p.enter[0], t("10:02:00"));
    assert_eq!(p.exit[0], t("10:07:30"));
}

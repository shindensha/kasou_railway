//! CP-SAT のサイドカーとのやりとり（T-506、11章「ソルバのタイムアウト・クラッシュ（サイドカー時）」）。
//!
//! 壊れ方のテストは試験用の子プロセス（fake_sidecar）で行う。本物のサイドカーのテストは、環境変数
//! `KASOU_ORTOOLS_SIDECAR` にその場所があるときだけ行う（CI の ci-freight で必ず設定する）。
//! trace: T-506
#![allow(clippy::unwrap_used)]

use rail_core::CancelToken;
use rail_opt::bench::{single_track, SingleTrackCase};
use rail_opt::{
    CpSatSolver, FallbackSolver, HighsSolver, MilpModel, MilpSolver, Sense, SolveLimits, SolveStatus,
    SolverError, VarKind,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn fake(mode: &str) -> CpSatSolver {
    CpSatSolver::new(env!("CARGO_BIN_EXE_fake-ortools-sidecar")).with_test_options(
        &[mode],
        Duration::from_secs(5),
        Duration::from_millis(300),
    )
}

fn small() -> MilpModel {
    // max 3x + 2y  s.t. x + y <= 4, x + 3y <= 6, x <= 3, 整数 → 11
    let mut m = MilpModel::new(Sense::Maximize);
    let x = m.add_var("x", VarKind::Integer, 0.0, 3.0, 3.0);
    let y = m.add_var("y", VarKind::Integer, 0.0, f64::INFINITY, 2.0);
    m.add_row("c1", f64::NEG_INFINITY, 4.0, vec![(x, 1.0), (y, 1.0)]);
    m.add_row("c2", f64::NEG_INFINITY, 6.0, vec![(x, 1.0), (y, 3.0)]);
    m
}

fn bench(sections: usize, trains_each_way: usize) -> MilpModel {
    single_track(SingleTrackCase {
        sections,
        trains_each_way,
        seed: 1,
    })
}

fn limits(t: f64) -> SolveLimits {
    SolveLimits {
        time_limit_s: Some(t),
        ..SolveLimits::default()
    }
}

fn run(s: &dyn MilpSolver, t: f64) -> Result<SolveStatus, SolverError> {
    s.solve(&small(), limits(t), &CancelToken::new())
        .map(|r| r.status)
}

#[test]
fn broken_sidecars_are_errors_not_hangs() {
    let t0 = Instant::now();
    let silent = fake("silent").with_test_options(&["silent"], Duration::from_millis(300), Duration::ZERO);
    for (s, why) in [
        (CpSatSolver::new("no/such/ortools-sidecar"), "起動できません"),
        (silent, "応答しません"),
        (fake("exit"), "応答しません"),
        (fake("old"), "版が合いません"),
        (fake("hang"), "時間の上限"),
        (fake("crash"), "途中で終わりました"),
        (fake("garbage"), "答えを読めません"),
    ] {
        // 2回目も同じ（捨てて起動し直す）
        for _ in 0..2 {
            match run(&s, 0.1) {
                Err(SolverError::Backend(e)) => assert!(e.contains(why), "{e}"),
                r => panic!("{why}: {r:?}"),
            }
        }
    }
    assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
    // 同じ子プロセスで続けて答える
    let ok = fake("ok");
    for _ in 0..3 {
        assert_eq!(run(&ok, 1.0).unwrap(), SolveStatus::Infeasible);
    }
}

#[test]
fn cancel_stops_a_running_solve() {
    let s = fake("hang");
    let c = CancelToken::new();
    let c2 = c.clone();
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c2.cancel();
    });
    let t0 = Instant::now();
    let r = s.solve(&small(), limits(60.0), &c);
    assert!(matches!(r, Err(SolverError::Cancelled)), "{r:?}");
    assert!(t0.elapsed() < Duration::from_secs(5));
    h.join().unwrap();

    // 起動応答を待っている最中でもキャンセルがすぐ効く
    let silent = fake("silent");
    let c = CancelToken::new();
    let c2 = c.clone();
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c2.cancel();
    });
    let t0 = Instant::now();
    let r = silent.solve(&small(), limits(60.0), &c);
    assert!(matches!(r, Err(SolverError::Cancelled)), "{r:?}");
    assert!(t0.elapsed() < Duration::from_secs(3));
    h.join().unwrap();

    // time_limit_s に NaN が来てもパニックせず解ける
    let ok = fake("ok");
    assert_eq!(run(&ok, f64::NAN).unwrap(), SolveStatus::Infeasible);
}

#[test]
fn falls_back_to_highs_and_gives_up_after_three_failures() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let l2 = log.clone();
    let s = FallbackSolver::new(fake("crash"), HighsSolver, move |e| {
        l2.lock().unwrap().push(e.to_string());
    });
    assert_eq!(s.name(), "cp-sat");
    for _ in 0..5 {
        let r = s.solve(&small(), limits(5.0), &CancelToken::new()).unwrap();
        assert_eq!(r.status, SolveStatus::Optimal);
        assert!((r.objective.unwrap() - 11.0).abs() < 1e-6);
        assert_eq!(s.name(), "highs");
    }
    // 3回続けて失敗したら、もう起動しない
    assert_eq!(log.lock().unwrap().len(), 3);
}

/// 本物のサイドカー：HiGHS と同じ答え、時間の上限、中断と再起動、同じシードで同じ結果
#[test]
fn real_sidecar_agrees_with_highs() {
    let Some(exe) = std::env::var_os("KASOU_ORTOOLS_SIDECAR") else {
        println!("KASOU_ORTOOLS_SIDECAR がないので省く");
        return;
    };
    let s = CpSatSolver::new(exe);
    let none = CancelToken::new();
    let r = s.solve(&small(), limits(10.0), &none).unwrap();
    assert_eq!(r.status, SolveStatus::Optimal);
    assert_eq!(r.values, vec![3.0, 1.0]);
    let mut bad = small();
    bad.add_row("no", 5.0, f64::INFINITY, vec![(0, 1.0)]);
    let r = s.solve(&bad, limits(10.0), &none).unwrap();
    assert_eq!(r.status, SolveStatus::Infeasible);
    // 1/3 は整数の係数に直せない → エラー（予備のソルバに任せる）
    let mut odd = small();
    odd.add_row("odd", 0.0, 1.0, vec![(0, 1.0 / 3.0)]);
    assert!(matches!(
        s.solve(&odd, limits(10.0), &none),
        Err(SolverError::Backend(_))
    ));

    // ダイヤの順序の例題（T-012）：小さいものは同じ最適値
    let m = bench(5, 3);
    let a = s.solve(&m, limits(60.0), &none).unwrap();
    let b = HighsSolver.solve(&m, limits(60.0), &none).unwrap();
    assert_eq!((a.status, b.status), (SolveStatus::Optimal, SolveStatus::Optimal));
    assert!(
        (a.objective.unwrap() - b.objective.unwrap()).abs() < 1e-3,
        "{a:?} {b:?}"
    );

    // 大きいもの：時間の上限で止まり、途中の中断もすぐ効く。そのあとも使える
    let big = bench(15, 12);
    let t0 = Instant::now();
    let r = s.solve(&big, limits(1.0), &none).unwrap();
    assert!(matches!(
        r.status,
        SolveStatus::Feasible | SolveStatus::NoSolution
    ));
    assert!(t0.elapsed() < Duration::from_secs(8), "{:?}", t0.elapsed());
    let c = CancelToken::new();
    let c2 = c.clone();
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c2.cancel();
    });
    let t0 = Instant::now();
    assert!(matches!(
        s.solve(&big, limits(60.0), &c),
        Err(SolverError::Cancelled)
    ));
    assert!(t0.elapsed() < Duration::from_secs(5));
    h.join().unwrap();
    // 反復の上限だけなら同じ結果
    let l = SolveLimits {
        time_limit_s: None,
        node_limit: Some(300),
        ..SolveLimits::default()
    };
    let x = s.solve(&big, l, &none).unwrap();
    let y = s.solve(&big, l, &none).unwrap();
    assert_eq!(x.values, y.values);
}

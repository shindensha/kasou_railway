//! 性能確認用の例題（T-012）：単線区間の列車順序決定（ジョブショップ型 MILP）。
//!
//! 駅 `S+1`、区間 `S`。上下の列車がそれぞれ最早発時刻を持ち、区間は単線（対向列車は同時に入れない）、
//! 同方向は続行時隔 `h` 以上。各区間・列車対に順序の 0-1 変数を置く（big-M）。目的は終着の遅れの合計の最小化。
//! 実際のダイヤ最適化（T-506）はこれより大きいので、どの規模から LNS（部分問題への分割）が必要かを測る。

use crate::model::{MilpModel, Sense, VarKind};
use rail_core::rng::{below, SeedTree};

#[derive(Debug, Clone, Copy)]
pub struct SingleTrackCase {
    pub sections: usize,
    pub trains_each_way: usize,
    pub seed: u64,
}

/// 例題を作る。時間の単位は秒。
pub fn single_track(case: SingleTrackCase) -> MilpModel {
    let mut rng = SeedTree::new(case.seed).derive("single-track");
    let s = case.sections;
    let n = case.trains_each_way * 2;
    let run: Vec<f64> = (0..s).map(|_| 180.0 + below(&mut rng, 241) as f64).collect(); // 3〜7分
    let headway = 120.0;
    let horizon = 4.0 * 3600.0;
    let big_m = horizon * 2.0;
    let mut m = MilpModel::new(Sense::Minimize);
    // 時間はすべて整数の秒
    m.grid = 1.0;
    // 列車 t の向き：偶数＝下り（区間 0→S-1）、奇数＝上り
    let mut dep = vec![vec![0usize; s]; n]; // dep[t][k] = 区間 k に入る時刻（向きに沿った順番の k）
    let mut planned_end = vec![0.0; n];
    for t in 0..n {
        let earliest = (t / 2) as f64 * 900.0 + below(&mut rng, 300) as f64; // 15分ごと＋ゆらぎ
        let mut base = earliest;
        for (k, slot) in dep[t].iter_mut().enumerate() {
            let sec = if t % 2 == 0 { k } else { s - 1 - k };
            let lb = if k == 0 { earliest } else { 0.0 };
            *slot = m.add_var(format!("d_{t}_{k}"), VarKind::Continuous, lb, horizon, 0.0);
            base += run[sec];
        }
        planned_end[t] = base;
        // 走行（停車は 0 以上）
        for k in 1..s {
            let sec_prev = if t % 2 == 0 { k - 1 } else { s - k };
            m.add_row(
                format!("run_{t}_{k}"),
                run[sec_prev],
                f64::INFINITY,
                vec![(dep[t][k], 1.0), (dep[t][k - 1], -1.0)],
            );
        }
        // 遅れ = 終着 - 計画終着（0 以上）
        let last_sec = if t % 2 == 0 { s - 1 } else { 0 };
        let delay = m.add_var(format!("late_{t}"), VarKind::Continuous, 0.0, f64::INFINITY, 1.0);
        m.add_row(
            format!("late_{t}"),
            run[last_sec] - planned_end[t],
            f64::INFINITY,
            vec![(delay, 1.0), (dep[t][s - 1], -1.0)],
        );
    }
    // 区間ごとの順序
    let idx = |t: usize, sec: usize| if t % 2 == 0 { sec } else { s - 1 - sec };
    for sec in 0..s {
        for a in 0..n {
            for b in (a + 1)..n {
                let (da, db) = (dep[a][idx(a, sec)], dep[b][idx(b, sec)]);
                let sep = if a % 2 == b % 2 { headway } else { run[sec] };
                let y = m.add_var(format!("y_{sec}_{a}_{b}"), VarKind::Binary, 0.0, 1.0, 0.0);
                // y=1: a が先、y=0: b が先
                m.add_row(
                    format!("ab_{sec}_{a}_{b}"),
                    sep - big_m,
                    f64::INFINITY,
                    vec![(db, 1.0), (da, -1.0), (y, -big_m)],
                );
                m.add_row(
                    format!("ba_{sec}_{a}_{b}"),
                    sep,
                    f64::INFINITY,
                    vec![(da, 1.0), (db, -1.0), (y, big_m)],
                );
            }
        }
    }
    m
}

//! T-012：HiGHS の計算時間を規模ごとに測り、Markdown の表で出す。
//! `cargo run -p rail-opt --release --example solver_spike`
use rail_core::CancelToken;
use rail_opt::bench::{single_track, SingleTrackCase};
use rail_opt::{HighsSolver, MilpSolver, SolveLimits};

fn main() {
    let cases = [(3, 3), (5, 4), (8, 6), (10, 8), (12, 10), (15, 12)];
    println!("| 区間 | 列車（上下計） | 変数 | うち0-1 | 制約 | 結果 | 目的値（遅れ秒） | 時間 |");
    println!("|---:|---:|---:|---:|---:|---|---:|---:|");
    for (s, n) in cases {
        let m = single_track(SingleTrackCase {
            sections: s,
            trains_each_way: n,
            seed: 1,
        });
        // 他のソルバ（OR-Tools CP-SAT）と同じ問題で比べるため、モデルを JSON で書き出せるようにする
        if let Ok(dir) = std::env::var("SPIKE_EXPORT_DIR") {
            let path = std::path::Path::new(&dir).join(format!("single_track_s{s}_n{}.json", n * 2));
            let _ = std::fs::create_dir_all(&dir);
            if let Ok(json) = serde_json::to_string(&m) {
                let _ = std::fs::write(&path, json);
            }
        }
        let limits = SolveLimits {
            time_limit_s: Some(30.0),
            ..Default::default()
        };
        let r = HighsSolver.solve(&m, limits, &CancelToken::new());
        match r {
            Ok(o) => println!(
                "| {s} | {} | {} | {} | {} | {:?} | {} | {:.2}s |",
                n * 2,
                m.vars.len(),
                m.n_integer(),
                m.rows.len(),
                o.status,
                o.objective
                    .map(|v| format!("{v:.0}"))
                    .unwrap_or_else(|| "-".into()),
                o.elapsed_ms as f64 / 1000.0
            ),
            Err(e) => println!(
                "| {s} | {} | {} | {} | {} | エラー {e} | - | - |",
                n * 2,
                m.vars.len(),
                m.n_integer(),
                m.rows.len()
            ),
        }
    }
}

//! T-012・T-506：ソルバの計算時間を規模ごとに測り、Markdown の表で出す。
//! `cargo run -p rail-opt --release --example solver_spike`
//! 環境変数 KASOU_ORTOOLS_SIDECAR にサイドカーの場所があれば、CP-SAT も同じ問題で測る。
use rail_core::CancelToken;
use rail_opt::bench::{single_track, SingleTrackCase};
use rail_opt::{CpSatSolver, HighsSolver, MilpSolver, SolveLimits};

fn main() {
    let mut solvers: Vec<Box<dyn MilpSolver>> = vec![Box::new(HighsSolver)];
    if let Some(p) = std::env::var_os("KASOU_ORTOOLS_SIDECAR") {
        solvers.push(Box::new(CpSatSolver::new(p)));
    }
    let limit: f64 = std::env::var("SPIKE_TIME_LIMIT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(30.0);
    println!("| 区間 | 列車（上下計） | 変数 | うち0-1 | 制約 | ソルバ | 結果 | 目的値（遅れ秒） | 時間 |");
    println!("|---:|---:|---:|---:|---:|---|---|---:|---:|");
    for (s, n) in [(3, 3), (5, 4), (8, 6), (10, 8), (12, 10), (15, 12)] {
        let m = single_track(SingleTrackCase {
            sections: s,
            trains_each_way: n,
            seed: 1,
        });
        // ほかの道具と同じ問題で比べるため、モデルを JSON で書き出せるようにする
        if let Ok(dir) = std::env::var("SPIKE_EXPORT_DIR") {
            let path = std::path::Path::new(&dir).join(format!("single_track_s{s}_n{}.json", n * 2));
            let _ = std::fs::create_dir_all(&dir);
            if let Ok(json) = serde_json::to_string(&m) {
                let _ = std::fs::write(&path, json);
            }
        }
        let limits = SolveLimits {
            time_limit_s: Some(limit),
            ..Default::default()
        };
        for solver in &solvers {
            let r = match solver.solve(&m, limits, &CancelToken::new()) {
                Ok(o) => format!(
                    "{:?} | {} | {:.2}s",
                    o.status,
                    o.objective
                        .map(|v| format!("{v:.0}"))
                        .unwrap_or_else(|| "-".into()),
                    o.elapsed_ms as f64 / 1000.0
                ),
                Err(e) => format!("エラー {e} | - | -"),
            };
            println!(
                "| {s} | {} | {} | {} | {} | {} | {r} |",
                n * 2,
                m.vars.len(),
                m.n_integer(),
                m.rows.len(),
                solver.name(),
            );
        }
    }
}

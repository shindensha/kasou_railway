//! 計算ワーカー（T-007）。
//!
//! 重い計算は UI スレッド・IPC スレッドで行わず、ここで別スレッドに出す。進捗はコールバックで通知し
//! （Tauri では Channel に流す）、[`CalcPool::cancel`] で中断できる。

use crate::api::{ApiError, ApiResult};
use rail_core::CancelToken;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub type JobId = u64;

/// 進捗通知。
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Progress {
    Started {
        job: JobId,
        name: String,
    },
    Step {
        job: JobId,
        done: u64,
        total: u64,
    },
    Finished {
        job: JobId,
        result: serde_json::Value,
        elapsed_ms: u64,
    },
    Cancelled {
        job: JobId,
    },
    Failed {
        job: JobId,
        error: ApiError,
    },
}

pub type ProgressSink = Arc<dyn Fn(Progress) + Send + Sync>;

/// 計算の実行環境（ジョブに渡される）。
pub struct JobCtx {
    pub job: JobId,
    pub cancel: CancelToken,
    sink: ProgressSink,
}

impl JobCtx {
    pub fn step(&self, done: u64, total: u64) {
        (self.sink)(Progress::Step {
            job: self.job,
            done,
            total,
        });
    }
}

/// ジョブの結果。`Cancelled` は中断を受けて途中で止めたとき。
pub enum JobOutcome {
    Done(serde_json::Value),
    Cancelled,
}

/// 計算スレッドの終了時（panic を含む）に実行中の一覧から外す。
struct RunningGuard {
    running: Arc<Mutex<BTreeMap<JobId, CancelToken>>>,
    job: JobId,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        // panic 中で Mutex が汚染されていても中身は使える
        let mut m = match self.running.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        };
        m.remove(&self.job);
    }
}

#[derive(Default, Clone)]
pub struct CalcPool {
    next: Arc<AtomicU64>,
    running: Arc<Mutex<BTreeMap<JobId, CancelToken>>>,
}

impl CalcPool {
    pub fn new() -> Self {
        Self::default()
    }

    /// ジョブを別スレッドで開始し、すぐに ID を返す。
    pub fn spawn<F>(&self, name: &str, sink: ProgressSink, f: F) -> ApiResult<JobId>
    where
        F: FnOnce(&JobCtx) -> ApiResult<JobOutcome> + Send + 'static,
    {
        let job = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel = CancelToken::new();
        if let Ok(mut m) = self.running.lock() {
            m.insert(job, cancel.clone());
        }
        let running = self.running.clone();
        let name = name.to_string();
        let spawned = std::thread::Builder::new()
            .name(format!("calc-{job}"))
            .spawn(move || {
                // ジョブが panic しても実行中の一覧から必ず消す
                let _cleanup = RunningGuard { running: running.clone(), job };
                let t0 = std::time::Instant::now();
                sink(Progress::Started { job, name: name.clone() });
                let ctx = JobCtx { job, cancel, sink: sink.clone() };
                let ev = match f(&ctx) {
                    Ok(JobOutcome::Done(result)) => {
                        Progress::Finished { job, result, elapsed_ms: t0.elapsed().as_millis() as u64 }
                    }
                    Ok(JobOutcome::Cancelled) => Progress::Cancelled { job },
                    Err(error) => Progress::Failed { job, error },
                };
                tracing::info!(job, name = %name, elapsed_ms = t0.elapsed().as_millis() as u64, "計算ジョブ終了");
                drop(_cleanup);
                sink(ev);
            });
        if let Err(e) = spawned {
            if let Ok(mut m) = self.running.lock() {
                m.remove(&job);
            }
            return Err(ApiError::internal(format!("計算スレッドを起動できません: {e}")));
        }
        Ok(job)
    }

    /// 中断を要求する。既に終わっていれば false。
    pub fn cancel(&self, job: JobId) -> bool {
        match self.running.lock() {
            Ok(m) => m.get(&job).map(|c| c.cancel()).is_some(),
            Err(_) => false,
        }
    }

    pub fn running(&self) -> Vec<JobId> {
        self.running
            .lock()
            .map(|m| m.keys().copied().collect())
            .unwrap_or_default()
    }
}

/// 診断用の重い計算（UI が固まらないことの確認に使う）。
///
/// 決定論的乱数で `duration_ms` のあいだ計算を続け、20 回に分けて進捗を出す。
pub fn diag_heavy_calc(ctx: &JobCtx, duration_ms: u64, seed: u64) -> ApiResult<JobOutcome> {
    use rand_core::RngCore;
    let mut rng = rail_core::rng::SeedTree::new(seed).derive("diag");
    let t0 = std::time::Instant::now();
    let total = 20u64;
    let mut acc: u64 = 0;
    let mut iters: u64 = 0;
    for i in 0..total {
        let until = duration_ms * (i + 1) / total;
        while (t0.elapsed().as_millis() as u64) < until {
            for _ in 0..10_000 {
                acc = acc.wrapping_add(rng.next_u64().rotate_left((iters % 63) as u32));
                iters += 1;
            }
            if ctx.cancel.is_cancelled() {
                return Ok(JobOutcome::Cancelled);
            }
        }
        ctx.step(i + 1, total);
    }
    Ok(JobOutcome::Done(
        serde_json::json!({ "iterations": iters, "checksum": format!("{acc:016x}") }),
    ))
}

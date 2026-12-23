//! OR-Tools CP-SAT による実装（既定のソルバ、OI-07）。別プロセスのサイドカー（`tools/ortools-sidecar`）
//! と標準入出力でやりとりする（02章 §1.1）。
//!
//! - サイドカーは初めて使うときに起動し、続けて使う（部分 MILP は1回の最適化で何十回も解くため）
//! - 中断・時間切れ・異常のときはプロセスを終わらせ、次に使うときに起動し直す。サイドカーが落ちても
//!   アプリは落ちない
//! - アプリが終わると標準入力が閉じ、サイドカーも自分で終わる
//! - サイドカーがない・使えないときは [`FallbackSolver`] が予備のソルバ（HiGHS）で解く
//!
//! CP-SAT は整数だけを扱うので、連続変数は 1/1000 の刻み（秒の変数ならミリ秒）の整数に直す
//! （[`model`]）。係数を整数に直せないモデルはエラーにし、予備のソルバに任せる。
//!
//! trace: T-506

mod model;
mod wire;

use crate::model::{MilpModel, SolveLimits, SolveOutcome, SolveStatus, SolverError};
use crate::MilpSolver;
use rail_core::CancelToken;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// サイドカーとの規約の版（`main.cc` の `kProtocol`）
const PROTOCOL: u32 = 1;
/// 起動の挨拶を待つ時間（ウイルス対策の検査で初回が遅いことがある）
const HELLO_WAIT: Duration = Duration::from_secs(20);
/// 計算時間の上限を過ぎてから、答えを待つ時間
const GRACE: Duration = Duration::from_secs(10);
/// 時間の上限なしで頼まれたときの、念のための上限 [s]（反復の上限では止まらない探索があるため）
const NO_LIMIT_S: f64 = 120.0;
/// 中断を確かめる間隔
const POLL: Duration = Duration::from_millis(20);
const MAX_FRAME: u32 = 256 << 20;

/// 動いているサイドカー。
struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    replies: Receiver<Vec<u8>>,
}

impl Drop for Proc {
    fn drop(&mut self) {
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_u32(r: &mut impl Read) -> std::io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

impl Proc {
    fn spawn(
        exe: &Path,
        args: &[OsString],
        hello_wait: Duration,
        cancel: &CancelToken,
    ) -> Result<Self, SolverError> {
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW：黒い窓を出さない
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| SolverError::Backend(format!("CP-SAT のサイドカーを起動できません（{e}）")))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (tx, replies) = channel();
        let mut p = Proc {
            child,
            stdin,
            replies,
        };
        let Some(mut out) = stdout else {
            return Err(SolverError::Backend("サイドカーの出力を読めません".into()));
        };
        std::thread::Builder::new()
            .name("cpsat-reader".into())
            .spawn(move || {
                let mut hello = [0u8; 4];
                // 挨拶は「版の4バイト」を1つの答えとして渡す
                if out.read_exact(&mut hello).is_err() || &hello != b"KCPS" {
                    return;
                }
                let Ok(v) = read_u32(&mut out) else { return };
                if tx.send(v.to_le_bytes().to_vec()).is_err() {
                    return;
                }
                while let Ok(n) = read_u32(&mut out) {
                    if n > MAX_FRAME {
                        return;
                    }
                    let mut b = vec![0u8; n as usize];
                    if out.read_exact(&mut b).is_err() || tx.send(b).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| SolverError::Backend(e.to_string()))?;
        let deadline = Instant::now() + hello_wait;
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            match p.replies.recv_timeout(rem.min(POLL)) {
                Ok(v) if v == PROTOCOL.to_le_bytes() => return Ok(p),
                Ok(_) => return Err(SolverError::Backend("CP-SAT のサイドカーの版が合いません".into())),
                Err(RecvTimeoutError::Disconnected) => {
                    let code = p.child.try_wait().ok().flatten();
                    return Err(SolverError::Backend(format!(
                        "CP-SAT のサイドカーが応答しません{}",
                        code.map(|c| format!("（{c}）")).unwrap_or_default()
                    )));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() {
                        return Err(SolverError::Cancelled);
                    }
                    if Instant::now() >= deadline {
                        let code = p.child.try_wait().ok().flatten();
                        return Err(SolverError::Backend(format!(
                            "CP-SAT のサイドカーが応答しません{}",
                            code.map(|c| format!("（{c}）")).unwrap_or_default()
                        )));
                    }
                }
            }
        }
    }

    fn send(&mut self, frames: [&[u8]; 2]) -> std::io::Result<()> {
        let Some(w) = self.stdin.as_mut() else {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        };
        for f in frames {
            let n = u32::try_from(f.len()).map_err(|_| std::io::ErrorKind::InvalidInput)?;
            w.write_all(&n.to_le_bytes())?;
            w.write_all(f)?;
        }
        w.flush()
    }
}

/// CP-SAT のサイドカー。
pub struct CpSatSolver {
    exe: PathBuf,
    args: Vec<OsString>,
    hello_wait: Duration,
    grace: Duration,
    proc: Mutex<Option<Proc>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CpSatSolver {
    /// サイドカーの実行ファイルの名前
    pub const EXE: &'static str = if cfg!(windows) {
        "ortools-sidecar.exe"
    } else {
        "ortools-sidecar"
    };

    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self {
            exe: exe.into(),
            args: Vec::new(),
            hello_wait: HELLO_WAIT,
            grace: GRACE,
            proc: Mutex::new(None),
        }
    }

    /// `dir`（アプリの実行ファイルと同じ場所）にサイドカーがあれば使う。
    pub fn beside(dir: &Path) -> Option<Self> {
        let exe = dir.join(Self::EXE);
        exe.is_file().then(|| Self::new(exe))
    }

    /// 起動の引数と待ち時間を変える（試験用）。
    #[doc(hidden)]
    pub fn with_test_options(mut self, args: &[&str], hello_wait: Duration, grace: Duration) -> Self {
        self.args = args.iter().map(OsString::from).collect();
        self.hello_wait = hello_wait;
        self.grace = grace;
        self
    }

    /// 1問を送って答えを待つ。失敗したらプロセスを捨てる（次に使うときに起動し直す）。
    fn ask(
        &self,
        params: &[u8],
        model: &[u8],
        limit: f64,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, SolverError> {
        let backend = |s: &str| SolverError::Backend(s.into());
        let mut slot = lock(&self.proc);
        // 使っていない間に落ちていたら起動し直す
        if slot
            .as_mut()
            .is_some_and(|p| !matches!(p.child.try_wait(), Ok(None)))
        {
            *slot = None;
        }
        let mut p = match slot.take() {
            Some(p) => p,
            None => Proc::spawn(&self.exe, &self.args, self.hello_wait, cancel)?,
        };
        p.send([params, model])
            .map_err(|e| SolverError::Backend(format!("サイドカーに送れません（{e}）")))?;
        let secs = if limit.is_finite() {
            limit.clamp(0.0, 86_400.0)
        } else {
            NO_LIMIT_S
        };
        let deadline = Instant::now() + Duration::from_secs_f64(secs) + self.grace;
        loop {
            match p.replies.recv_timeout(POLL) {
                Ok(r) => {
                    *slot = Some(p);
                    return Ok(r);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(backend("サイドカーが計算の途中で終わりました"));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() {
                        return Err(SolverError::Cancelled);
                    }
                    if Instant::now() > deadline {
                        return Err(backend("サイドカーが時間の上限を過ぎても答えません"));
                    }
                }
            }
        }
    }
}

impl MilpSolver for CpSatSolver {
    fn name(&self) -> &'static str {
        "cp-sat"
    }

    fn solve(
        &self,
        m: &MilpModel,
        limits: SolveLimits,
        cancel: &CancelToken,
    ) -> Result<SolveOutcome, SolverError> {
        if cancel.is_cancelled() {
            return Err(SolverError::Cancelled);
        }
        let t0 = Instant::now();
        let cp = model::to_cp(m).map_err(SolverError::Backend)?;
        let none = |status| SolveOutcome {
            status,
            objective: None,
            values: vec![],
            elapsed_ms: t0.elapsed().as_millis() as u64,
        };
        if cp.empty {
            return Ok(none(SolveStatus::Infeasible));
        }
        let reply = self.ask(
            &wire::encode_params(&limits, m.grid <= 0.001),
            &wire::encode_model(&cp),
            limits.time_limit_s.unwrap_or(NO_LIMIT_S),
            cancel,
        )?;
        let r = wire::decode_response(&reply)
            .ok_or_else(|| SolverError::Backend("サイドカーの答えを読めません".into()))?;
        let status = match r.status {
            wire::Status::Optimal => SolveStatus::Optimal,
            wire::Status::Feasible => SolveStatus::Feasible,
            wire::Status::Infeasible => return Ok(none(SolveStatus::Infeasible)),
            wire::Status::Unknown => return Ok(none(SolveStatus::NoSolution)),
            wire::Status::Invalid => {
                return Err(SolverError::Backend(format!(
                    "CP-SAT がモデルを受け付けません（{}）",
                    r.info
                )))
            }
        };
        if r.solution.len() != m.vars.len() {
            return Err(SolverError::Backend("サイドカーの解の長さが合いません".into()));
        }
        let values = cp.values(&r.solution);
        Ok(SolveOutcome {
            status,
            objective: Some(m.vars.iter().zip(&values).map(|(v, x)| v.obj * x).sum()),
            values,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        })
    }
}

/// 続けてこの回数だけ失敗したら、主のソルバを使うのをやめる
const GIVE_UP: u32 = 3;

/// 主のソルバが使えないとき、予備のソルバで解く（OI-07：CP-SAT が使えなければ HiGHS）。
pub struct FallbackSolver<A, B> {
    main: A,
    spare: B,
    failures: AtomicU32,
    /// 失敗の理由を知らせる（ログ）
    on_failure: Box<dyn Fn(&str) + Send + Sync>,
}

impl<A: MilpSolver, B: MilpSolver> FallbackSolver<A, B> {
    pub fn new(main: A, spare: B, on_failure: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self {
            main,
            spare,
            failures: AtomicU32::new(0),
            on_failure: Box::new(on_failure),
        }
    }
}

impl<A: MilpSolver, B: MilpSolver> MilpSolver for FallbackSolver<A, B> {
    /// いま使っているソルバ（直前に失敗していれば予備）
    fn name(&self) -> &'static str {
        if self.failures.load(Ordering::Relaxed) == 0 {
            self.main.name()
        } else {
            self.spare.name()
        }
    }

    fn solve(
        &self,
        m: &MilpModel,
        limits: SolveLimits,
        cancel: &CancelToken,
    ) -> Result<SolveOutcome, SolverError> {
        if self.failures.load(Ordering::Relaxed) < GIVE_UP {
            match self.main.solve(m, limits, cancel) {
                Err(SolverError::Backend(why)) => {
                    self.failures.fetch_add(1, Ordering::Relaxed);
                    (self.on_failure)(&why);
                }
                r => {
                    self.failures.store(0, Ordering::Relaxed);
                    return r;
                }
            }
        }
        self.spare.solve(m, limits, cancel)
    }
}

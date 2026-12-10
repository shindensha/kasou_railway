//! `svc-writer` スレッド（02章 §5.1）。
//!
//! 開いているプロジェクト（[`Store`]）と Undo 履歴はこのスレッドだけが持つ。
//! 他のスレッドは [`Writer::call`] でクロージャを送り、結果を待つ。

use crate::api::{ApiError, ApiResult};
use crossbeam_channel::{bounded, unbounded, Sender};
use freight_world::freight_profile;
use rail_core::command::History;
use rail_core::error::codes;
use rail_core::id::StableId;
use rail_store::{NewProject, OpenReport, ProjectMeta, Store};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

/// 書き込みスレッドが持つ状態。
#[derive(Default)]
pub struct WriterState {
    pub store: Option<Store>,
    pub history: History<Store>,
}

type Job = Box<dyn FnOnce(&mut WriterState) + Send>;

/// UI に返すプロジェクト情報。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProjectInfo {
    pub path: String,
    pub meta: ProjectMeta,
    pub schema_versions: Vec<(String, u32)>,
    pub opened_report: Option<OpenReport>,
}

pub struct Writer {
    tx: Option<Sender<Job>>,
    handle: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn spawn() -> std::io::Result<Self> {
        let (tx, rx) = unbounded::<Job>();
        let handle = std::thread::Builder::new()
            .name("svc-writer".into())
            .spawn(move || {
                let mut st = WriterState::default();
                for job in rx {
                    job(&mut st);
                }
                if let Some(s) = st.store.take() {
                    if let Err(e) = s.close() {
                        tracing::warn!(error = %e, "終了時のプロジェクトのクローズに失敗");
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    /// 書き込みスレッドで `f` を実行し、結果を待つ。
    pub fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut WriterState) -> R + Send + 'static,
    ) -> ApiResult<R> {
        let (rtx, rrx) = bounded::<R>(1);
        let tx = self
            .tx
            .as_ref()
            .ok_or_else(|| ApiError::internal("svc-writer は停止しています"))?;
        tx.send(Box::new(move |st| {
            let _ = rtx.send(f(st));
        }))
        .map_err(|_| ApiError::internal("svc-writer は停止しています"))?;
        rrx.recv()
            .map_err(|_| ApiError::internal("svc-writer が応答しません（panic の可能性）"))
    }

    pub fn new_project(&self, path: PathBuf, name: String, seed: Option<u64>) -> ApiResult<ProjectInfo> {
        self.call(move |st| {
            let now = crate::now_ms();
            let seed = seed.unwrap_or_else(|| now as u64 ^ ((std::process::id() as u64) << 32));
            let mut rng = rail_core::rng::SeedTree::new(seed ^ now as u64).derive("project-uuid");
            let uuid = StableId::v7_from_rng(now.max(0) as u64, &mut rng).to_string();
            // 作成に成功してから既存プロジェクトを閉じる（失敗時に元のプロジェクトを失わない）
            let s = Store::create(
                &path,
                freight_profile(),
                NewProject {
                    uuid,
                    name,
                    seed,
                    now_ms: now,
                },
            )?;
            let info = info_of(&s, None)?;
            tracing::info!(project = %info.meta.name, "プロジェクトを作成しました");
            replace_store(st, s);
            Ok(info)
        })?
    }

    pub fn open_project(&self, path: PathBuf) -> ApiResult<ProjectInfo> {
        self.call(move |st| {
            // 同じファイルを開き直す場合のみ、WAL チェックポイント競合を避けるため先に閉じる
            let reopening_same = st
                .store
                .as_ref()
                .is_some_and(|cur| is_same_path(cur.path(), &path));
            if reopening_same {
                close_current(st)?;
            }
            let (s, rep) = Store::open(&path, freight_profile(), crate::now_ms(), None)?;
            let info = info_of(&s, Some(rep))?;
            tracing::info!(project = %info.meta.name, "プロジェクトを開きました");
            replace_store(st, s);
            Ok(info)
        })?
    }

    pub fn close_project(&self) -> ApiResult<()> {
        self.call(close_current)?
    }

    pub fn current(&self) -> ApiResult<Option<ProjectInfo>> {
        self.call(|st| st.store.as_ref().map(|s| info_of(s, None)).transpose())?
    }

    pub fn save(&self) -> ApiResult<ProjectInfo> {
        self.call(|st| {
            let s = st.store.as_ref().ok_or_else(no_project)?;
            s.save(crate::now_ms())?;
            info_of(s, None)
        })?
    }

    pub fn undo(&self) -> ApiResult<String> {
        self.call(|st| {
            let s = st.store.as_mut().ok_or_else(no_project)?;
            st.history.undo(s).map_err(ApiError::from)
        })?
    }

    pub fn redo(&self) -> ApiResult<String> {
        self.call(|st| {
            let s = st.store.as_mut().ok_or_else(no_project)?;
            st.history.redo(s).map_err(ApiError::from)
        })?
    }

    /// スレッドを止める（開いているプロジェクトは閉じる）。
    pub fn shutdown(&mut self) {
        self.tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(crate) fn no_project() -> ApiError {
    ApiError::new(codes::NOT_FOUND, "プロジェクトが開かれていません")
}

fn close_current(st: &mut WriterState) -> ApiResult<()> {
    if let Some(s) = st.store.take() {
        s.close()?;
    }
    st.history.clear();
    Ok(())
}

fn replace_store(st: &mut WriterState, next: Store) {
    if let Some(old) = st.store.replace(next) {
        if let Err(e) = old.close() {
            tracing::warn!(error = %e, "切り替え前のプロジェクトのクローズに失敗");
        }
    }
    st.history.clear();
}

fn is_same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn info_of(s: &Store, rep: Option<OpenReport>) -> ApiResult<ProjectInfo> {
    Ok(ProjectInfo {
        path: display_path(s.path()),
        meta: s.meta()?,
        schema_versions: s.schema_versions()?,
        opened_report: rep,
    })
}

fn display_path(p: &Path) -> String {
    p.display().to_string()
}

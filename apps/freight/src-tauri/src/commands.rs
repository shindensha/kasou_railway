//! Tauri コマンド。命名は `<domain>_<verb>`、戻り値は `Result<T, ApiError>`（02章 §4.2）。
//! 重い処理はここで行わず、svc-writer か計算ワーカーに渡す（T-007）。

use crate::AppState;
use app_service_freight::calc::{diag_heavy_calc as heavy, Progress};
use app_service_freight::{ApiError, ApiResult, JobId, ProjectInfo};
use rail_core::ErrorCode;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::State;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

#[derive(Serialize)]
pub struct AppInfo {
    name: &'static str,
    version: &'static str,
    log_dir: String,
    debug: bool,
}

#[tauri::command]
pub fn app_info(st: State<'_, AppState>) -> AppInfo {
    AppInfo {
        name: "創造貨物鉄路",
        version: env!("CARGO_PKG_VERSION"),
        log_dir: rail_app_support::sanitize(&st.log_dir.display().to_string()),
        debug: cfg!(debug_assertions),
    }
}

/// ファイル選択はダイアログを Rust 側で出し、利用者が選んだパスだけを扱う（02章 §8.2）。
fn pick_save(app: &tauri::AppHandle, default_name: &str) -> Option<PathBuf> {
    app.dialog()
        .file()
        .set_title("新しいプロジェクトの保存先")
        .set_file_name(format!("{default_name}.krf"))
        .add_filter("創造貨物鉄路のプロジェクト", &["krf"])
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
}

fn pick_open(app: &tauri::AppHandle) -> Option<PathBuf> {
    app.dialog()
        .file()
        .set_title("プロジェクトを開く")
        .add_filter("創造貨物鉄路のプロジェクト", &["krf"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
}

fn sanitize_name(name: &str) -> String {
    let n: String = name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
        .take(80)
        .collect();
    let n = n.trim().to_string();
    if n.is_empty() {
        "新しい貨物鉄道".into()
    } else {
        n
    }
}

#[tauri::command]
pub async fn project_new(
    app: tauri::AppHandle,
    st: State<'_, AppState>,
    name: String,
) -> ApiResult<Option<ProjectInfo>> {
    let name = sanitize_name(&name);
    let app2 = app.clone();
    let fname = name.clone();
    let path = tauri::async_runtime::spawn_blocking(move || pick_save(&app2, &fname))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let Some(mut path) = path else { return Ok(None) };
    if path.extension().is_none() {
        path.set_extension("krf");
    }
    if path.exists() {
        // 上書きはしない（OS の確認で「はい」を選んでも、既存ファイルは残す）
        return Err(ApiError::new(
            ErrorCode::new("DAT", 9),
            "同じ名前のファイルが既にあります。別の名前を指定してください。",
        ));
    }
    st.writer.new_project(path, name, None).map(Some)
}

#[tauri::command]
pub async fn project_open(app: tauri::AppHandle, st: State<'_, AppState>) -> ApiResult<Option<ProjectInfo>> {
    let path = tauri::async_runtime::spawn_blocking(move || pick_open(&app))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    match path {
        Some(p) => st.writer.open_project(p).map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
pub fn project_close(st: State<'_, AppState>) -> ApiResult<()> {
    st.writer.close_project()
}

#[tauri::command]
pub fn project_current(st: State<'_, AppState>) -> ApiResult<Option<ProjectInfo>> {
    st.writer.current()
}

#[tauri::command]
pub fn project_save(st: State<'_, AppState>) -> ApiResult<ProjectInfo> {
    st.writer.save()
}

#[tauri::command]
pub fn edit_undo(st: State<'_, AppState>) -> ApiResult<String> {
    st.writer.undo()
}

#[tauri::command]
pub fn edit_redo(st: State<'_, AppState>) -> ApiResult<String> {
    st.writer.redo()
}

/// 診断用の重い計算。進捗は Channel で返す（02章 §4.2）。
#[tauri::command]
pub fn diag_heavy_calc(
    st: State<'_, AppState>,
    duration_ms: u64,
    on_progress: Channel<Progress>,
) -> ApiResult<JobId> {
    let duration_ms = duration_ms.min(60_000);
    let sink = Arc::new(move |p: Progress| {
        let _ = on_progress.send(p);
    });
    st.calc.spawn("診断：重い計算", sink, move |ctx| {
        heavy(ctx, duration_ms, 20270112)
    })
}

#[tauri::command]
pub fn diag_cancel(st: State<'_, AppState>, job: JobId) -> bool {
    st.calc.cancel(job)
}

#[derive(Serialize)]
pub struct UrlCheck {
    allowed: bool,
    reason: Option<String>,
}

/// 許可リストの判定だけを行う（実際には接続しない）。
#[tauri::command]
pub fn diag_check_url(url: String) -> UrlCheck {
    match rail_net::NetPolicy::default().check(&url) {
        Ok(_) => UrlCheck {
            allowed: true,
            reason: None,
        },
        Err(b) => {
            tracing::warn!(url = %url, reason = %b, "許可されていない通信先（診断）");
            UrlCheck {
                allowed: false,
                reason: Some(b.to_string()),
            }
        }
    }
}

/// 意図的な panic（T-010 の確認用）。別スレッドで起こすのでアプリは終了しない。
#[tauri::command]
pub fn diag_panic() {
    let _ = std::thread::Builder::new().name("diag-panic".into()).spawn(|| {
        panic!("診断のための意図的なエラーです");
    });
}

#[tauri::command]
pub fn log_frontend(level: String, message: String) {
    let message: String = rail_app_support::sanitize(&message).chars().take(2000).collect();
    match level.as_str() {
        "error" => tracing::error!(target: "frontend", "{message}"),
        "warn" => tracing::warn!(target: "frontend", "{message}"),
        _ => tracing::info!(target: "frontend", "{message}"),
    }
}

#[tauri::command]
pub fn open_log_dir(app: tauri::AppHandle, st: State<'_, AppState>) -> ApiResult<()> {
    std::fs::create_dir_all(&st.log_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    app.opener()
        .open_path(st.log_dir.display().to_string(), None::<&str>)
        .map_err(|e| ApiError::internal(e.to_string()))
}

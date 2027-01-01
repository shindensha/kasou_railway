//! Tauri コマンド。命名は `<domain>_<verb>`、戻り値は `Result<T, ApiError>`（02章 §4.2）。
//! 重い処理はここで行わず、svc-writer か計算ワーカーに渡す（T-007）。

use crate::AppState;
use app_service_freight::calc::{diag_heavy_calc as heavy, Progress};
use app_service_freight::{ApiError, ApiResult, JobId, ProjectInfo, Writer};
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
/// E2E 試験用：環境変数 `FREIGHT_E2E_PROJECT` があれば、ファイルを選ぶ画面を出さずにそのパスを使う
/// （WebDriver では OS のファイル選択画面を操作できないため。通常の起動では設定しない）。
fn e2e_project_path() -> Option<PathBuf> {
    std::env::var_os("FREIGHT_E2E_PROJECT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn pick_save(app: &tauri::AppHandle, default_name: &str) -> Option<PathBuf> {
    if let Some(p) = e2e_project_path() {
        return Some(p);
    }
    app.dialog()
        .file()
        .set_title("新しいプロジェクトの保存先")
        .set_file_name(format!("{default_name}.krf"))
        .add_filter("創造貨物鉄路のプロジェクト", &["krf"])
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
}

fn pick_open(app: &tauri::AppHandle) -> Option<PathBuf> {
    if let Some(p) = e2e_project_path() {
        return Some(p);
    }
    app.dialog()
        .file()
        .set_title("プロジェクトを開く")
        .add_filter("創造貨物鉄路のプロジェクト", &["krf"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
}

/// ファイル名に使えない文字・Windows の予約名（CON・NUL・COM1 など）・末尾のドットと空白を除く。
fn sanitize_name(name: &str) -> String {
    let n: String = name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
        .take(80)
        .collect();
    let n = n.trim().trim_end_matches(['.', ' ']).to_string();
    if n.is_empty() {
        return "新しい貨物鉄道".into();
    }
    let stem = n.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if reserved {
        format!("_{n}")
    } else {
        n
    }
}

/// svc-writer への呼び出しは待ち時間があり得るので、IPC・画面のスレッドを塞がないよう別スレッドで待つ。
async fn on_writer<T, F>(st: &State<'_, AppState>, f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&Writer) -> ApiResult<T> + Send + 'static,
{
    let w = st.writer.clone();
    tauri::async_runtime::spawn_blocking(move || f(&w))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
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
    let res = on_writer(&st, move |w| w.new_project(path, name, None))
        .await
        .map(Some);
    if res.is_ok() {
        app_service_freight::proposal::run_reject(&st.adjust_ctl, None);
    }
    res
}

#[tauri::command]
pub async fn project_open(app: tauri::AppHandle, st: State<'_, AppState>) -> ApiResult<Option<ProjectInfo>> {
    let path = tauri::async_runtime::spawn_blocking(move || pick_open(&app))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    match path {
        Some(p) => {
            let res = on_writer(&st, move |w| w.open_project(p)).await.map(Some);
            if res.is_ok() {
                app_service_freight::proposal::run_reject(&st.adjust_ctl, None);
            }
            res
        }
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn project_close(st: State<'_, AppState>) -> ApiResult<()> {
    let res = on_writer(&st, |w| w.close_project()).await;
    app_service_freight::proposal::run_reject(&st.adjust_ctl, None);
    res
}

#[tauri::command]
pub async fn project_current(st: State<'_, AppState>) -> ApiResult<Option<ProjectInfo>> {
    on_writer(&st, |w| w.current()).await
}

#[tauri::command]
pub async fn project_save(st: State<'_, AppState>) -> ApiResult<ProjectInfo> {
    on_writer(&st, |w| w.save()).await
}

#[tauri::command]
pub async fn edit_undo(st: State<'_, AppState>) -> ApiResult<String> {
    on_writer(&st, |w| w.undo()).await
}

#[tauri::command]
pub async fn edit_redo(st: State<'_, AppState>) -> ApiResult<String> {
    on_writer(&st, |w| w.redo()).await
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

/// 線形の下書きを計算する（T-105）。保存はしない。
#[tauri::command]
pub async fn align_compute(
    ips: Vec<app_service_freight::align::IpInput>,
) -> ApiResult<app_service_freight::align::AlignView> {
    tauri::async_runtime::spawn_blocking(move || app_service_freight::align::compute(&ips))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}

/// 縦断・制約・構造物・制限速度の下書きを計算する（T-106〜T-110）。地表の標高は国土地理院から取る。
#[tauri::command]
pub async fn profile_compute(
    st: State<'_, AppState>,
    input: app_service_freight::profile::ProfileInput,
) -> ApiResult<app_service_freight::profile::ProfileView> {
    let terrain = st.terrain.clone();
    let w = st.writer.clone();
    let mut input = input;
    tauri::async_runtime::spawn_blocking(move || {
        let net = app_service_freight::network::prepare_profile(&w, &mut input)?;
        app_service_freight::profile::compute_with(&input, terrain.as_ref(), &net)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
}

/// 線形の下書きを線路網に確定する（T-111）。制約を確かめ、元に戻せる操作として記録する。
#[tauri::command]
pub async fn network_commit(
    st: State<'_, AppState>,
    input: app_service_freight::network::CommitInput,
) -> ApiResult<app_service_freight::network::CommitResult> {
    let terrain = st.terrain.clone();
    let w = st.writer.clone();
    let mut input = input;
    tauri::async_runtime::spawn_blocking(move || {
        let net = app_service_freight::network::prepare_profile(&w, &mut input.profile)?;
        let prepared = app_service_freight::network::prepare_commit(&input, terrain.as_ref(), &net)?;
        app_service_freight::network::commit(&w, prepared)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
}

/// 自動ルート候補（T-113）。下書きの IP を始点・経由点・終点にして、最短距離・勾配優先・バランス（・建設費優先）を作る。
#[tauri::command]
pub async fn route_candidates(
    st: State<'_, AppState>,
    input: app_service_freight::route::CandidateInput,
) -> ApiResult<app_service_freight::route::CandidatesView> {
    let terrain = st.terrain.clone();
    let w = st.writer.clone();
    let ctl = st.route_ctl.clone();
    ctl.cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    ctl.percent.store(0, std::sync::atomic::Ordering::Relaxed);
    tauri::async_runtime::spawn_blocking(move || {
        let net = app_service_freight::network::current(&w)?;
        app_service_freight::route::compute(&input, terrain.as_ref(), &net, &ctl)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
}

/// 自動ルート候補の探索を取り消す。
#[tauri::command]
pub fn route_cancel(st: State<'_, AppState>) {
    st.route_ctl
        .cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
}

/// 自動ルート候補の探索の進み具合（0〜100）。
#[tauri::command]
pub fn route_progress(st: State<'_, AppState>) -> u32 {
    st.route_ctl.percent.load(std::sync::atomic::Ordering::Relaxed)
}

/// 確定した線路の詳細（編集画面用）。
#[tauri::command]
pub async fn network_detail(
    st: State<'_, AppState>,
    id: i64,
) -> ApiResult<app_service_freight::netedit::SegDetail> {
    on_writer(&st, move |w| {
        let net = app_service_freight::network::current(w)?;
        app_service_freight::netedit::detail(&net, rail_track::SegmentId::new(id))
    })
    .await
}

/// 確定した線路の変更（制約を確かめてから、元に戻せる操作として記録）。
#[tauri::command]
pub async fn network_update(
    st: State<'_, AppState>,
    input: app_service_freight::netedit::UpdateInput,
) -> ApiResult<()> {
    let terrain = st.terrain.clone();
    let w = st.writer.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app_service_freight::network::update_checked(&w, terrain.as_ref(), input)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
}

/// 確定した線路の削除（親なら並行線も）。
#[tauri::command]
pub async fn network_delete(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| {
        app_service_freight::netmodel::edit(w, move |n| {
            Ok((
                app_service_freight::netedit::delete(n, rail_track::SegmentId::new(id))?,
                (),
            ))
        })
    })
    .await
}

/// 並行線の追従の解除。
#[tauri::command]
pub async fn network_detach(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| {
        app_service_freight::netmodel::edit(w, move |n| {
            app_service_freight::netedit::detach(n, rail_track::SegmentId::new(id))?;
            Ok((format!("線路 {id} の追従の解除"), ()))
        })
    })
    .await
}

/// 渡り線の追加。
#[tauri::command]
pub async fn network_crossover(
    st: State<'_, AppState>,
    input: app_service_freight::netedit::CrossoverInput,
) -> ApiResult<i64> {
    on_writer(&st, move |w| {
        app_service_freight::netmodel::edit(w, move |n| app_service_freight::netedit::crossover(n, &input))
    })
    .await
}

/// 分岐器の番数。
#[tauri::command]
pub async fn network_switch_number(st: State<'_, AppState>, node: i64, number: u8) -> ApiResult<()> {
    on_writer(&st, move |w| {
        app_service_freight::netmodel::edit(w, move |n| {
            Ok((
                app_service_freight::netedit::set_switch_number(n, node, number)?,
                (),
            ))
        })
    })
    .await
}

/// 路線の名前・色・起点キロ程・キロ程の飛び（T-116）。
#[tauri::command]
pub async fn network_line_update(
    st: State<'_, AppState>,
    input: app_service_freight::netedit::LineInput,
) -> ApiResult<()> {
    on_writer(&st, move |w| {
        app_service_freight::netmodel::edit(w, move |n| {
            Ok((app_service_freight::netedit::update_line(n, &input)?, ()))
        })
    })
    .await
}

/// 線路の設定（立体交差の離隔・建設費の単価）。
#[tauri::command]
pub async fn track_settings_get(
    st: State<'_, AppState>,
) -> ApiResult<app_service_freight::network::TrackSettings> {
    on_writer(&st, app_service_freight::network::settings).await
}

#[tauri::command]
pub async fn track_settings_set(
    st: State<'_, AppState>,
    settings: app_service_freight::network::TrackSettings,
) -> ApiResult<()> {
    on_writer(&st, move |w| {
        app_service_freight::network::set_settings(w, settings)
    })
    .await
}

/// 線路網全体の建設費（T-114）。
#[tauri::command]
pub async fn network_cost(st: State<'_, AppState>) -> ApiResult<app_service_freight::network::NetCost> {
    let terrain = st.terrain.clone();
    let w = st.writer.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let net = app_service_freight::network::current(&w)?;
        let set = app_service_freight::network::settings(&w)?;
        app_service_freight::network::network_cost(&net, terrain.as_ref(), &set)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
}

/// 建設費モード（T-114）。
#[tauri::command]
pub async fn cost_mode_get(st: State<'_, AppState>) -> ApiResult<bool> {
    on_writer(&st, app_service_freight::network::cost_mode).await
}

/// 建設費モードを変える（元に戻せる）。
#[tauri::command]
pub async fn cost_mode_set(st: State<'_, AppState>, on: bool) -> ApiResult<()> {
    on_writer(&st, move |w| app_service_freight::network::set_cost_mode(w, on)).await
}

/// 確定した線路網（地図と一覧用、T-111・T-116）。
#[tauri::command]
pub async fn network_view(st: State<'_, AppState>) -> ApiResult<app_service_freight::network::NetView> {
    on_writer(&st, app_service_freight::network::current_view).await
}

/// 地図の出典（MAP-003）。文言とリンク先は Rust 側の定義を使う。
#[tauri::command]
pub fn map_attribution(st: State<'_, AppState>) -> rail_terrain::Attribution {
    st.terrain.attribution()
}

/// 出典のリンクを既定のブラウザで開く。開けるのは出典のページだけ（任意の URL は受け取らない）。
#[tauri::command]
pub fn open_attribution_link(app: tauri::AppHandle, st: State<'_, AppState>) -> ApiResult<()> {
    let url = st.terrain.attribution().url;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| ApiError::internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::sanitize_name;

    #[test]
    fn names_are_safe_for_windows() {
        assert_eq!(sanitize_name("九州/貨物:線*"), "九州貨物線");
        assert_eq!(sanitize_name("  "), "新しい貨物鉄道");
        assert_eq!(sanitize_name("CON"), "_CON");
        assert_eq!(sanitize_name("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_name("com3"), "_com3");
        assert_eq!(sanitize_name("COM0"), "COM0");
        assert_eq!(sanitize_name("CONSOLE"), "CONSOLE");
        assert_eq!(sanitize_name("貨物線. . "), "貨物線");
    }
}

// ---- 車両（M3：T-301・T-307・FT-002）と走行計算（T-304・FT-005） ----

use app_service_freight::stock as stk;

/// 車両の一覧（形式・個体・編成）。
#[tauri::command]
pub async fn stock_view(st: State<'_, AppState>) -> ApiResult<stk::StockView> {
    on_writer(&st, stk::view).await
}

/// 形式の追加（id なし）・変更。返り値は形式の ID。
#[tauri::command]
pub async fn stock_type_save(st: State<'_, AppState>, id: Option<i64>, data: stk::TypeDto) -> ApiResult<i64> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::save_type(d, id, data))).await
}

#[tauri::command]
pub async fn stock_type_delete(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::delete_type(d, id))).await
}

/// 運行図表（路線の駅・列車のスジ・交換と追越し・競合、T-405・T-502）。
#[tauri::command]
pub async fn diagram_view(
    st: State<'_, AppState>,
    line_id: Option<i64>,
) -> ApiResult<app_service_freight::timetable::DiagramView> {
    on_writer(&st, move |w| app_service_freight::timetable::view(w, line_id)).await
}

/// 列車の作成・変更（時刻は走行計算と余裕時分から、T-401・T-402。元に戻せる）。
#[tauri::command]
pub async fn train_save(
    st: State<'_, AppState>,
    input: app_service_freight::timetable::SaveInput,
) -> ApiResult<app_service_freight::timetable::DiagramView> {
    on_writer(&st, move |w| app_service_freight::timetable::run_save(w, input)).await
}

/// 時刻表のセルの編集（時刻・扱い・列車番号・種別・列車名、T-404。元に戻せる）。
#[tauri::command]
pub async fn train_cell_edit(
    st: State<'_, AppState>,
    input: app_service_freight::timetable::CellInput,
) -> ApiResult<app_service_freight::timetable::DiagramView> {
    on_writer(&st, move |w| app_service_freight::timetable::run_cell(w, input)).await
}

/// 図表で駅の発車をドラッグ（停車時間の変更、T-406。元に戻せる）。
#[tauri::command]
pub async fn train_drag_stop(
    st: State<'_, AppState>,
    input: app_service_freight::timetable::DragInput,
) -> ApiResult<app_service_freight::timetable::DiagramView> {
    on_writer(&st, move |w| app_service_freight::timetable::run_drag(w, input)).await
}

/// 列車の削除（元に戻せる）。
#[tauri::command]
pub async fn trains_delete(
    st: State<'_, AppState>,
    input: app_service_freight::timetable::IdsInput,
) -> ApiResult<app_service_freight::timetable::DiagramView> {
    on_writer(&st, move |w| app_service_freight::timetable::run_delete(w, input)).await
}

/// 路線の列車の自動調整（局所修復・全体最適化、T-503〜T-506）。変更案を返し、ダイヤは変えない（T-508）。
/// 計算の間も書き込みスレッドは空いている。
#[tauri::command]
pub async fn trains_adjust(
    st: State<'_, AppState>,
    input: app_service_freight::adjust::AdjustInput,
) -> ApiResult<app_service_freight::adjust::AdjustView> {
    let ctl = st.adjust_ctl.clone();
    let solver = st.solver.clone();
    on_writer(&st, move |w| {
        app_service_freight::adjust::run_adjust(w, &ctl, solver.as_ref(), input)
    })
    .await
}

/// 自動調整の進み具合（暫定解、T-506）。
#[tauri::command]
pub fn adjust_progress(st: State<'_, AppState>) -> app_service_freight::adjust::AdjustProgress {
    st.adjust_ctl.progress()
}

/// 自動調整を止める。`keep` なら、そこまでの最も良い案を使う。
#[tauri::command]
pub fn adjust_stop(st: State<'_, AppState>, keep: bool) -> bool {
    st.adjust_ctl.stop(keep)
}

/// 変更案の採用（全部か、選んだ列車だけ。元に戻せる。T-508）。
#[tauri::command]
pub async fn proposal_accept(
    st: State<'_, AppState>,
    input: app_service_freight::proposal::AcceptInput,
) -> ApiResult<app_service_freight::timetable::DiagramView> {
    let ctl = st.adjust_ctl.clone();
    on_writer(&st, move |w| {
        app_service_freight::proposal::run_accept(w, &ctl, input)
    })
    .await
}

/// 変更案の却下（`id` がなければ全部）。プロジェクトには触らない。
#[tauri::command]
pub fn proposal_reject(
    st: State<'_, AppState>,
    id: Option<u64>,
) -> Vec<app_service_freight::proposal::ProposalView> {
    app_service_freight::proposal::run_reject(&st.adjust_ctl, id)
}

/// 列車の時刻の平行移動（元に戻せる）。
#[tauri::command]
pub async fn trains_shift(
    st: State<'_, AppState>,
    input: app_service_freight::timetable::IdsInput,
) -> ApiResult<app_service_freight::timetable::DiagramView> {
    on_writer(&st, move |w| app_service_freight::timetable::run_shift(w, input)).await
}

/// コンテナ形式・個体・コンテナ車の積付けの一覧（FT-302）。
#[tauri::command]
pub async fn container_view(
    st: State<'_, AppState>,
) -> ApiResult<app_service_freight::containers::ContainersView> {
    on_writer(&st, app_service_freight::containers::view).await
}

/// コンテナ形式・個体の編集と、積込・積付けなどの操作（FT-302、元に戻せる）。
#[tauri::command]
pub async fn container_edit(
    st: State<'_, AppState>,
    input: app_service_freight::containers::ContainerEdit,
) -> ApiResult<app_service_freight::containers::ContainersView> {
    on_writer(&st, move |w| app_service_freight::containers::run_edit(w, input)).await
}

/// 貨車形式・貨車個体の一覧（FT-301）。
#[tauri::command]
pub async fn wagon_view(st: State<'_, AppState>) -> ApiResult<app_service_freight::wagons::WagonsView> {
    on_writer(&st, app_service_freight::wagons::view).await
}

/// 貨車形式の貨物の項目の設定・解除（FT-301、元に戻せる）。
#[tauri::command]
pub async fn wagon_spec_save(
    st: State<'_, AppState>,
    input: app_service_freight::wagons::SpecInput,
) -> ApiResult<app_service_freight::wagons::WagonsView> {
    on_writer(&st, move |w| app_service_freight::wagons::run_save_spec(w, input)).await
}

/// 貨車個体への操作（積込・取卸・検修・置き場所など、FT-301、元に戻せる）。
#[tauri::command]
pub async fn wagon_act(
    st: State<'_, AppState>,
    input: app_service_freight::wagons::ActInput,
) -> ApiResult<app_service_freight::wagons::WagonsView> {
    on_writer(&st, move |w| app_service_freight::wagons::run_act(w, input)).await
}

/// 見本の形式・個体・編成を追加する。
#[tauri::command]
pub async fn stock_add_samples(st: State<'_, AppState>) -> ApiResult<()> {
    on_writer(&st, |w| {
        stk::edit(w, app_service_freight::stock_presets::add_samples)
    })
    .await
}

#[tauri::command]
pub async fn stock_units_add(st: State<'_, AppState>, input: stk::AddUnitsInput) -> ApiResult<Vec<i64>> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::add_units(d, input))).await
}

#[tauri::command]
pub async fn stock_unit_rename(st: State<'_, AppState>, id: i64, code: String) -> ApiResult<()> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::rename_unit(d, id, code))).await
}

#[tauri::command]
pub async fn stock_units_delete(st: State<'_, AppState>, ids: Vec<i64>) -> ApiResult<()> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::delete_units(d, ids))).await
}

/// 編成の保存（並べ替え・向き・積載・車両の出し入れを含む）。返り値は編成の ID。
#[tauri::command]
pub async fn stock_consist_save(st: State<'_, AppState>, input: stk::ConsistInput) -> ApiResult<i64> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::save_consist(d, input))).await
}

#[tauri::command]
pub async fn stock_consist_delete(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::delete_consist(d, id))).await
}

/// 解結。返り値は後ろ側の新しい編成の ID。
#[tauri::command]
pub async fn stock_consist_split(st: State<'_, AppState>, id: i64, at: usize) -> ApiResult<i64> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::split_consist(d, id, at))).await
}

#[tauri::command]
pub async fn stock_consist_couple(
    st: State<'_, AppState>,
    id: i64,
    other: i64,
    at_front: bool,
) -> ApiResult<()> {
    on_writer(&st, move |w| {
        stk::edit(w, move |d| stk::couple_consists(d, id, other, at_front))
    })
    .await
}

#[tauri::command]
pub async fn stock_consist_turn(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| stk::edit(w, move |d| stk::turn_consist(d, id))).await
}

/// 編成を路線に沿って走らせる走行計算。
#[tauri::command]
pub async fn run_compute(
    st: State<'_, AppState>,
    input: app_service_freight::runpath::RunInput,
) -> ApiResult<app_service_freight::runpath::RunView> {
    on_writer(&st, move |w| app_service_freight::runpath::run(w, input)).await
}

/// 品目・種類のカタログ（調整を重ねたもの、FT-201・FT-202）。
#[tauri::command]
pub async fn industry_catalog(
    st: State<'_, AppState>,
) -> ApiResult<app_service_freight::industry::CatalogView> {
    on_writer(&st, app_service_freight::industry::read).await
}

/// 品目・種類の調整（FIND-010、元に戻せる）。
#[tauri::command]
pub async fn industry_edit(
    st: State<'_, AppState>,
    edit: app_service_freight::industry::CatalogEdit,
) -> ApiResult<app_service_freight::industry::CatalogView> {
    on_writer(&st, move |w| app_service_freight::industry::edit(w, edit)).await
}

/// 拠点の一覧と、置ける種類（FT-206）。
#[tauri::command]
pub async fn site_list(st: State<'_, AppState>) -> ApiResult<app_service_freight::sites::SitesView> {
    on_writer(&st, app_service_freight::sites::list).await
}

/// 拠点を置く・直す・消す（FT-206・FT-209、元に戻せる）。
#[tauri::command]
pub async fn site_edit(
    st: State<'_, AppState>,
    edit: app_service_freight::sites::SiteEdit,
) -> ApiResult<app_service_freight::sites::SitesView> {
    let ul = st.underlay.clone();
    on_writer(&st, move |w| app_service_freight::sites::edit(w, ul, edit)).await
}

/// 見えている範囲の下絵（FT-207）。
#[tauri::command]
pub async fn underlay_query(
    st: State<'_, AppState>,
    query: app_service_freight::underlay::UnderlayQuery,
) -> ApiResult<app_service_freight::underlay::UnderlayView> {
    let ul = st.underlay.clone();
    on_writer(&st, move |w| {
        app_service_freight::underlay::run_query(w, ul, query)
    })
    .await
}

/// 下絵の形を切る（FT-207）。`polygon` は下絵の外周か、前に切った区画。
#[tauri::command]
pub async fn underlay_split(
    st: State<'_, AppState>,
    id: i64,
    polygon: Vec<[f64; 2]>,
    knife: Vec<[f64; 2]>,
) -> ApiResult<[app_service_freight::underlay::SplitPart; 2]> {
    let ul = st.underlay.clone();
    on_writer(&st, move |w| {
        app_service_freight::underlay::run_split(w, ul, id, polygon, knife)
    })
    .await
}

/// 下絵の id を指定して読む（入れ子の子を採用するときなど、FT-207）。
#[tauri::command]
pub async fn underlay_get(
    st: State<'_, AppState>,
    ids: Vec<i64>,
) -> ApiResult<Vec<app_service_freight::underlay::UnderlayItem>> {
    let ul = st.underlay.clone();
    on_writer(&st, move |w| app_service_freight::underlay::run_get(w, ul, ids)).await
}

/// 範囲を指定した一括採用の候補（FT-208）。
#[tauri::command]
pub async fn underlay_bulk(
    st: State<'_, AppState>,
    area: Vec<[f64; 2]>,
) -> ApiResult<Vec<app_service_freight::underlay::BulkCandidate>> {
    let ul = st.underlay.clone();
    on_writer(&st, move |w| app_service_freight::underlay::run_bulk(w, ul, area)).await
}

/// 拠点の詳細と日ごとの見通し（FT-211）。
#[tauri::command]
pub async fn site_detail(
    st: State<'_, AppState>,
    id: i64,
    days: u32,
) -> ApiResult<app_service_freight::sites::SiteDetail> {
    on_writer(&st, move |w| app_service_freight::sites::get_detail(w, id, days)).await
}

/// 港の一覧と出典（FT-212）。
#[tauri::command]
pub async fn port_list(st: State<'_, AppState>) -> ApiResult<app_service_freight::ports::PortsView> {
    let ul = st.underlay.clone();
    on_writer(&st, move |w| app_service_freight::ports::list(w, ul)).await
}

/// 港データの取り込み・港の調整（新設・移動はできない、AC-F18-2）。
#[tauri::command]
pub async fn port_edit(
    st: State<'_, AppState>,
    edit: app_service_freight::ports::PortEdit,
) -> ApiResult<app_service_freight::ports::PortsView> {
    let ul = st.underlay.clone();
    on_writer(&st, move |w| app_service_freight::ports::edit(w, ul, edit)).await
}

/// 港の詳細（ふ頭・取扱品目・見通し・定期便、FT-212・FT-213）。
#[tauri::command]
pub async fn port_detail(
    st: State<'_, AppState>,
    id: i64,
    days: u32,
) -> ApiResult<app_service_freight::ports::PortDetail> {
    on_writer(&st, move |w| app_service_freight::ports::get_detail(w, id, days)).await
}

/// 機回しの手順と所要時間（FT-009）。
#[tauri::command]
pub async fn runaround_compute(
    st: State<'_, AppState>,
    input: app_service_freight::runaround::RunaroundInput,
) -> ApiResult<app_service_freight::runaround::RunaroundView> {
    on_writer(&st, move |w| app_service_freight::runaround::run(w, input)).await
}

// ---- 駅と配線（M3：T-201〜T-204・FT-003） ----

use app_service_freight::station as stn;

fn net_edit<R: Send + 'static>(
    w: &app_service_freight::Writer,
    f: impl FnOnce(&mut app_service_freight::network::Network) -> ApiResult<(String, R)> + Send + 'static,
) -> ApiResult<R> {
    app_service_freight::netmodel::edit(w, f)
}

/// 駅の一覧（プロジェクトがなければ空）。
#[tauri::command]
pub async fn station_list(st: State<'_, AppState>) -> ApiResult<Vec<stn::StationView>> {
    on_writer(&st, |w| {
        let net = app_service_freight::network::current(w)?;
        Ok(stn::list(&net))
    })
    .await
}

/// 駅の詳細（配線図・線路・分岐器・ホーム）。
#[tauri::command]
pub async fn station_detail(st: State<'_, AppState>, id: i64) -> ApiResult<stn::StationDetail> {
    on_writer(&st, move |w| {
        stn::detail(&app_service_freight::network::current(w)?, id)
    })
    .await
}

/// すべてのホーム（走行計算の停車に使う）。
#[tauri::command]
pub async fn station_platforms(st: State<'_, AppState>) -> ApiResult<Vec<stn::PlatformView>> {
    on_writer(&st, |w| {
        Ok(stn::platforms(&app_service_freight::network::current(w)?))
    })
    .await
}

#[tauri::command]
pub async fn station_save(st: State<'_, AppState>, input: stn::StationInput) -> ApiResult<i64> {
    on_writer(&st, move |w| net_edit(w, move |n| stn::save_station(n, &input))).await
}

#[tauri::command]
pub async fn station_delete(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| Ok((stn::delete_station(n, id)?, ())))
    })
    .await
}

#[tauri::command]
pub async fn station_role_set(st: State<'_, AppState>, input: stn::RoleInput) -> ApiResult<()> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| Ok((stn::set_role(n, &input)?, ())))
    })
    .await
}

#[tauri::command]
pub async fn station_platform_save(st: State<'_, AppState>, input: stn::PlatformInput) -> ApiResult<i64> {
    on_writer(&st, move |w| net_edit(w, move |n| stn::save_platform(n, &input))).await
}

#[tauri::command]
pub async fn station_platform_delete(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| Ok((stn::delete_platform(n, id)?, ())))
    })
    .await
}

/// 分岐側の制限速度の上書き（null で番数からの既定値に戻す）。
#[tauri::command]
pub async fn station_switch_speed(st: State<'_, AppState>, node: i64, speed: Option<f64>) -> ApiResult<()> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| Ok((stn::set_switch_speed(n, node, speed)?, ())))
    })
    .await
}

/// 番線を足す（本線から分岐して並行し、本線に戻る線路）。返り値は新しい線路の ID。
#[tauri::command]
pub async fn station_add_track(st: State<'_, AppState>, input: stn::AddTrackInput) -> ApiResult<i64> {
    on_writer(&st, move |w| net_edit(w, move |n| stn::add_track(n, &input))).await
}

// ---- 貨物駅の構内（FT-401） ----

/// 駅の区画（操車場・引き込み線・コンテナホーム）と、荷役区間・コンテナホーム・集配圏。
#[tauri::command]
pub async fn facility_view(
    st: State<'_, AppState>,
    station: i64,
) -> ApiResult<app_service_freight::facility::FacilityView> {
    on_writer(&st, move |w| app_service_freight::facility::get_view(w, station)).await
}

/// 地図に描く荷役区間・コンテナホーム（すべての駅）。
#[tauri::command]
pub async fn facility_map(
    st: State<'_, AppState>,
) -> ApiResult<Vec<app_service_freight::facility::FacilityLine>> {
    on_writer(&st, |w| {
        app_service_freight::facility::map_lines(&app_service_freight::network::current(w)?)
    })
    .await
}

/// 区画を足す（番線・用途・荷役区間かコンテナホームまでを1つの操作で）。返り値は作った番線。
#[tauri::command]
pub async fn facility_zone_add(
    st: State<'_, AppState>,
    input: app_service_freight::facility::ZoneInput,
) -> ApiResult<Vec<i64>> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| app_service_freight::facility::add_zone(n, &input))
    })
    .await
}

#[tauri::command]
pub async fn facility_spot_save(
    st: State<'_, AppState>,
    input: app_service_freight::facility::SpotInput,
) -> ApiResult<i64> {
    on_writer(&st, move |w| {
        app_service_freight::facility::run_save_spot(w, input)
    })
    .await
}

#[tauri::command]
pub async fn facility_spot_delete(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| {
            Ok((app_service_freight::facility::delete_spot(n, id)?, ()))
        })
    })
    .await
}

#[tauri::command]
pub async fn facility_dock_save(
    st: State<'_, AppState>,
    input: app_service_freight::facility::DockInput,
) -> ApiResult<i64> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| app_service_freight::facility::save_dock(n, &input))
    })
    .await
}

#[tauri::command]
pub async fn facility_dock_delete(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| {
            Ok((app_service_freight::facility::delete_dock(n, id)?, ()))
        })
    })
    .await
}

// ---- 配線テンプレート・配線能力・留置線（M3：T-205・T-206・T-213） ----

/// 配線テンプレートの一覧。
#[tauri::command]
pub fn station_templates() -> Vec<app_service_freight::template::TemplateView> {
    app_service_freight::template::list()
}

/// テンプレートを駅に当てはめる（全体で1つの「元に戻す」操作）。返り値は作った番線。
#[tauri::command]
pub async fn station_apply_template(
    st: State<'_, AppState>,
    input: app_service_freight::template::ApplyTemplateInput,
) -> ApiResult<Vec<i64>> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| app_service_freight::template::apply(n, &input))
    })
    .await
}

/// 駅の配線能力（列車長 `len` で判定）と、操車場・留置線の集計。
#[tauri::command]
pub async fn station_capability(
    st: State<'_, AppState>,
    id: i64,
    len: f64,
) -> ApiResult<stn::CapabilityView> {
    on_writer(&st, move |w| {
        stn::capability(&app_service_freight::network::current(w)?, id, len)
    })
    .await
}

/// 留置計画を調べる（収容超過・出庫の順の矛盾）。
#[tauri::command]
pub async fn station_stabling_check(
    st: State<'_, AppState>,
    input: stn::StablingInput,
) -> ApiResult<Vec<stn::StablingResult>> {
    on_writer(&st, move |w| {
        stn::check_stabling(&app_service_freight::network::current(w)?, &input)
    })
    .await
}

// ---- 軌道回路・信号機（T-207・T-208） ----

use app_service_freight::signalling as sig;

/// 信号設備の全体（継目・信号機・軌道回路・検査の結果）。
#[tauri::command]
pub async fn signalling_view(st: State<'_, AppState>) -> ApiResult<sig::SignallingView> {
    on_writer(&st, |w| Ok(sig::view(&app_service_freight::network::current(w)?))).await
}

/// 自動の継目・信号機を置き直す（手動の要素と消した印は残す）。
#[tauri::command]
pub async fn signalling_generate(
    st: State<'_, AppState>,
    input: sig::GenerateInput,
) -> ApiResult<sig::GenerateResult> {
    on_writer(&st, move |w| net_edit(w, move |n| sig::generate_into(n, &input))).await
}

/// 信号設備をすべて消す。
#[tauri::command]
pub async fn signalling_clear(st: State<'_, AppState>) -> ApiResult<usize> {
    on_writer(&st, |w| net_edit(w, sig::clear)).await
}

/// 信号機を足す（手動）。
#[tauri::command]
pub async fn signal_add(st: State<'_, AppState>, input: sig::AddSignalInput) -> ApiResult<i64> {
    on_writer(&st, move |w| net_edit(w, move |n| sig::add_signal(n, &input))).await
}

/// 信号機を直す（名前・種別・位置・向き・現示体系）。
#[tauri::command]
pub async fn signal_update(st: State<'_, AppState>, input: sig::UpdateSignalInput) -> ApiResult<()> {
    on_writer(&st, move |w| net_edit(w, move |n| sig::update_signal(n, &input))).await
}

/// 信号機を消す。
#[tauri::command]
pub async fn signal_remove(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| net_edit(w, move |n| sig::remove_signal(n, id))).await
}

/// 継目を足す（軌道回路を分ける）。
#[tauri::command]
pub async fn joint_add(st: State<'_, AppState>, segment: i64, at_m: f64) -> ApiResult<i64> {
    on_writer(&st, move |w| {
        net_edit(w, move |n| sig::add_joint(n, segment, at_m))
    })
    .await
}

/// 継目を消す（軌道回路をつなぐ）。
#[tauri::command]
pub async fn joint_remove(st: State<'_, AppState>, id: i64) -> ApiResult<()> {
    on_writer(&st, move |w| net_edit(w, move |n| sig::remove_joint(n, id))).await
}

// ---- 進路・連動（T-209・T-210） ----

use app_service_freight::interlocking as ilk;

/// 進路の一覧と競合表。
#[tauri::command]
pub async fn routes_view(st: State<'_, AppState>) -> ApiResult<ilk::RoutesView> {
    on_writer(&st, |w| Ok(ilk::view(&app_service_freight::network::current(w)?))).await
}

/// 新しい連動装置で、進路をこの順に設定してみる。
#[tauri::command]
pub async fn routes_try(st: State<'_, AppState>, input: ilk::TryInput) -> ApiResult<Vec<ilk::TryResult>> {
    on_writer(&st, move |w| {
        ilk::try_set(&app_service_freight::network::current(w)?, &input)
    })
    .await
}

/// 連動の自己点検（ランダムな操作と列車の移動で安全不変条件を確かめる）。
#[tauri::command]
pub async fn interlock_self_check(st: State<'_, AppState>, steps: usize) -> ApiResult<ilk::SelfCheck> {
    on_writer(&st, move |w| {
        ilk::self_check(&app_service_freight::network::current(w)?, steps, 1)
    })
    .await
}

// ---- 閉塞方式（T-211） ----

use app_service_freight::blocks;

/// 駅間区間と閉塞方式の一覧。
#[tauri::command]
pub async fn blocks_view(st: State<'_, AppState>) -> ApiResult<Vec<blocks::SectionView>> {
    on_writer(&st, |w| {
        Ok(blocks::view(&app_service_freight::network::current(w)?))
    })
    .await
}

/// 駅間区間の閉塞方式を設定する（方式なしで既定に戻す）。
#[tauri::command]
pub async fn block_set(st: State<'_, AppState>, input: blocks::SetBlockInput) -> ApiResult<()> {
    on_writer(&st, move |w| net_edit(w, move |n| blocks::set(n, &input))).await
}

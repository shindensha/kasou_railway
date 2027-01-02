//! 創造貨物鉄路のアプリ本体（Tauri）。
//!
//! trace: T-002, T-007, T-009, T-010, T-103, FT-008

mod commands;
mod tiles;

use app_service_freight::{CalcPool, Writer};
use rail_app_support::{app_data_dir, init_logging, install_panic_hook, LogConfig};
use serde::Serialize;
use std::sync::{Arc, OnceLock};
use tauri::{Emitter, Manager};

pub const PRODUCT: &str = "freight";

/// アプリ全体の状態（Tauri の managed state）。
pub struct AppState {
    pub writer: Arc<Writer>,
    /// 地形・地図タイル（国土地理院）。取得したタイルは保存しない。
    pub terrain: Arc<dyn rail_terrain::TerrainProvider>,
    pub calc: CalcPool,
    pub log_dir: std::path::PathBuf,
    /// 自動ルート候補の進み具合と取り消し（T-113）
    pub route_ctl: Arc<app_service_freight::route::RouteControl>,
    /// 自動調整の進み具合と停止（T-506）
    pub adjust_ctl: Arc<app_service_freight::adjust::AdjustControl>,
    /// ダイヤの最適化に使うソルバ（CP-SAT のサイドカー。なければ・使えなければ HiGHS、OI-07）
    pub solver: Arc<dyn rail_opt::MilpSolver>,
    /// 同梱の下絵DB（港データ、FT-212）。なければ None
    pub underlay: Option<std::path::PathBuf>,
}

/// 下絵DB（underlay.sqlite）の場所：環境変数 FREIGHT_UNDERLAY、なければ実行ファイルの隣の data/underlay.sqlite。
fn underlay_path() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("FREIGHT_UNDERLAY").filter(|p| !p.is_empty()) {
        return Some(std::path::PathBuf::from(p));
    }
    let p = std::env::current_exe()
        .ok()?
        .parent()?
        .join("data")
        .join("underlay.sqlite");
    p.exists().then_some(p)
}

/// ダイヤの最適化のソルバ（OI-07）：アプリと同じ場所にサイドカーがあれば CP-SAT を使い、使えなければ HiGHS。
fn dia_solver() -> Arc<dyn rail_opt::MilpSolver> {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    match dir.and_then(|d| rail_opt::CpSatSolver::beside(&d)) {
        Some(s) => {
            tracing::info!("ダイヤの最適化：CP-SAT（サイドカー）を使います");
            Arc::new(rail_opt::FallbackSolver::new(s, rail_opt::HighsSolver, |why| {
                tracing::warn!(reason = why, "CP-SAT が使えないので HiGHS で解きます");
            }))
        }
        None => {
            tracing::info!("ダイヤの最適化：サイドカーがないので HiGHS を使います");
            Arc::new(rail_opt::HighsSolver)
        }
    }
}

/// panic を画面に知らせるための通知内容。
#[derive(Clone, Serialize)]
struct FatalPayload {
    message: String,
    location: Option<String>,
    crash_file: Option<String>,
}

static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

/// wry が WebView2 に既定で渡す引数（wry 0.5x の値。これを上書きすると既定の無効化が外れるので、足すときは含める）
const WRY_DEFAULT_BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

/// メインウィンドウを作る。
///
/// 起動スモーク（WebDriver）では Edge Driver が環境変数 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`・
/// `WEBVIEW2_USER_DATA_FOLDER` で WebView2 に接続の設定を渡す。wry はブラウザ引数とデータフォルダを
/// 明示的に指定するため、これらの環境変数があるときは、その値を引き継いでウィンドウを作る。
fn create_main_window(app: &mut tauri::App) -> tauri::Result<()> {
    let mut b = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
        .title("創造貨物鉄路")
        .inner_size(1440.0, 900.0)
        .min_inner_size(1024.0, 640.0);
    if let Ok(extra) = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") {
        if !extra.trim().is_empty() {
            tracing::info!("WebView2 の追加引数を引き継ぎます（自動テスト）");
            b = b.additional_browser_args(&format!("{WRY_DEFAULT_BROWSER_ARGS} {extra}"));
        }
    }
    if let Some(dir) = std::env::var_os("WEBVIEW2_USER_DATA_FOLDER") {
        b = b.data_directory(std::path::PathBuf::from(dir));
    }
    b.build()?;
    Ok(())
}

pub fn run() {
    let data_dir = app_data_dir(PRODUCT);
    let log_dir = data_dir.join("logs");
    // ログの初期化に失敗してもアプリは起動する（標準エラーに出すだけ）
    let _log_guard = match init_logging(&LogConfig::new(log_dir.clone(), PRODUCT)) {
        Ok(g) => Some(g),
        Err(e) => {
            eprintln!("ログを初期化できません: {e}");
            None
        }
    };
    install_panic_hook(
        data_dir.join("crash"),
        PRODUCT,
        env!("CARGO_PKG_VERSION"),
        Some(Arc::new(|r| {
            // 緊急保存は M1 では不要（編集データがまだ無い）。T-807 で自動保存と合わせて実装する。
            if let Some(app) = APP_HANDLE.get() {
                let _ = app.emit(
                    "app://fatal",
                    FatalPayload {
                        message: r.message.clone(),
                        location: r.location.clone(),
                        crash_file: r
                            .file
                            .as_ref()
                            .map(|p| rail_app_support::sanitize(&p.display().to_string())),
                    },
                );
            }
        })),
    );
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "創造貨物鉄路を起動します");

    let writer = match Writer::spawn() {
        Ok(w) => w,
        Err(e) => {
            tracing::error!(error = %e, "svc-writer を起動できません");
            return;
        }
    };

    let client = Arc::new(rail_net::NetClient::gsi(env!("CARGO_PKG_VERSION")));
    let terrain: Arc<dyn rail_terrain::TerrainProvider> = Arc::new(rail_terrain::GsiTerrain::new(Box::new(
        rail_terrain::NetTileSource::new(client),
    )));
    let tiles_terrain = terrain.clone();

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            route_ctl: Arc::new(app_service_freight::route::RouteControl::default()),
            adjust_ctl: Arc::default(),
            solver: dia_solver(),
            writer: Arc::new(writer),
            terrain,
            calc: CalcPool::new(),
            log_dir,
            underlay: underlay_path(),
        })
        .register_asynchronous_uri_scheme_protocol("gsi", move |_ctx, request, responder| {
            let t = tiles_terrain.clone();
            // 取得は時間がかかるので、IPC・画面のスレッドを塞がないよう別スレッドで行う
            tauri::async_runtime::spawn_blocking(move || responder.respond(tiles::handle(&t, &request)));
        })
        .setup(|app| {
            let _ = APP_HANDLE.set(app.handle().clone());
            create_main_window(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::project_new,
            commands::project_open,
            commands::project_close,
            commands::project_current,
            commands::project_save,
            commands::edit_undo,
            commands::edit_redo,
            commands::diag_heavy_calc,
            commands::diag_cancel,
            commands::diag_check_url,
            commands::diag_panic,
            commands::log_frontend,
            commands::open_log_dir,
            commands::map_attribution,
            commands::align_compute,
            commands::profile_compute,
            commands::network_commit,
            commands::network_view,
            commands::route_candidates,
            commands::route_cancel,
            commands::route_progress,
            commands::network_detail,
            commands::network_update,
            commands::network_delete,
            commands::network_detach,
            commands::network_crossover,
            commands::network_switch_number,
            commands::network_line_update,
            commands::stock_view,
            commands::stock_type_save,
            commands::stock_type_delete,
            commands::stock_add_samples,
            commands::stock_units_add,
            commands::stock_unit_rename,
            commands::stock_units_delete,
            commands::stock_consist_save,
            commands::stock_consist_delete,
            commands::stock_consist_split,
            commands::stock_consist_couple,
            commands::stock_consist_turn,
            commands::diagram_view,
            commands::train_save,
            commands::train_cell_edit,
            commands::train_drag_stop,
            commands::trains_delete,
            commands::trains_shift,
            commands::trains_adjust,
            commands::adjust_progress,
            commands::adjust_stop,
            commands::proposal_accept,
            commands::proposal_reject,
            commands::container_view,
            commands::container_edit,
            commands::wagon_view,
            commands::wagon_spec_save,
            commands::wagon_act,
            commands::run_compute,
            commands::runaround_compute,
            commands::industry_catalog,
            commands::industry_edit,
            commands::site_list,
            commands::site_edit,
            commands::site_detail,
            commands::underlay_query,
            commands::underlay_get,
            commands::underlay_split,
            commands::underlay_bulk,
            commands::port_list,
            commands::port_edit,
            commands::port_detail,
            commands::station_list,
            commands::station_detail,
            commands::station_platforms,
            commands::station_save,
            commands::station_delete,
            commands::station_role_set,
            commands::station_platform_save,
            commands::station_platform_delete,
            commands::station_switch_speed,
            commands::station_add_track,
            commands::facility_view,
            commands::facility_map,
            commands::facility_zone_add,
            commands::facility_spot_save,
            commands::facility_spot_delete,
            commands::facility_dock_save,
            commands::facility_dock_delete,
            commands::station_templates,
            commands::station_apply_template,
            commands::station_capability,
            commands::station_stabling_check,
            commands::signalling_view,
            commands::signalling_generate,
            commands::signalling_clear,
            commands::signal_add,
            commands::signal_update,
            commands::signal_remove,
            commands::joint_add,
            commands::joint_remove,
            commands::routes_view,
            commands::routes_try,
            commands::interlock_self_check,
            commands::blocks_view,
            commands::block_set,
            commands::track_settings_get,
            commands::track_settings_set,
            commands::network_cost,
            commands::cost_mode_get,
            commands::cost_mode_set,
            commands::open_attribution_link,
        ])
        .on_window_event(|w, ev| {
            if let tauri::WindowEvent::Destroyed = ev {
                if let Some(st) = w.app_handle().try_state::<AppState>() {
                    let _ = st.writer.close_project();
                }
            }
        })
        .run(tauri::generate_context!());
    if let Err(e) = result {
        tracing::error!(error = %e, "アプリの実行に失敗しました");
    }
    tracing::info!("終了しました");
}

//! # rail-app-support
//!
//! アプリ共通の土台（02章 §7・§9、NFR-006・NFR-012）。
//!
//! - ローカルログ：JSON Lines、日次ローテーション、7日保持、合計 100MB 上限
//! - panic の記録：クラッシュ記録ファイルを書き、アプリに通知する（**外部送信はしない**）
//! - 個人情報の除去：ユーザーのホームフォルダを `%USERPROFILE%` に置き換える
//!
//! trace: T-010

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use tracing_appender::non_blocking::WorkerGuard;

/// ログ・クラッシュ記録を置くフォルダ。
///
/// Windows：`%LOCALAPPDATA%\kasou_railway\<product>\`、その他：`~/.local/state/kasou_railway/<product>/`。
pub fn app_data_dir(product: &str) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_STATE_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("kasou_railway").join(product)
}

/// ホームフォルダのパスを `%USERPROFILE%` に置き換える（ログにユーザー名を残さない）。
pub fn sanitize(text: &str) -> String {
    let mut out = text.to_string();
    for var in ["USERPROFILE", "HOME"] {
        if let Some(home) = std::env::var_os(var) {
            let h = home.to_string_lossy().to_string();
            if h.len() > 3 {
                // Windows のパスは大文字小文字を区別せず、/ 区切りでも現れる
                out = replace_ignore_ascii_case(&out, &h, "%USERPROFILE%");
                out = replace_ignore_ascii_case(&out, &h.replace('\\', "/"), "%USERPROFILE%");
            }
        }
    }
    out
}

/// ASCII の大文字小文字を区別せずに置き換える（`C:\Users\Name` と `c:\users\name` を同一視）。
pub fn replace_ignore_ascii_case(text: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return text.to_string();
    }
    let lower_text = text.to_ascii_lowercase();
    let lower_from = from.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    // to_ascii_lowercase はバイト位置を変えないので、位置はそのまま元の文字列に使える
    while let Some(pos) = lower_text[i..].find(&lower_from) {
        out.push_str(&text[i..i + pos]);
        out.push_str(to);
        i += pos + from.len();
    }
    out.push_str(&text[i..]);
    out
}

/// ログ設定。
#[derive(Debug, Clone)]
pub struct LogConfig {
    pub dir: PathBuf,
    /// ファイル名の接頭辞（例 `freight`）
    pub prefix: String,
    /// `info` / `debug` など（`RUST_LOG` があればそちらを優先）
    pub level: String,
    pub max_files: usize,
    pub max_total_bytes: u64,
}

impl LogConfig {
    pub fn new(dir: PathBuf, prefix: &str) -> Self {
        Self {
            dir,
            prefix: prefix.to_string(),
            level: "info".into(),
            max_files: 7,
            max_total_bytes: 100 * 1024 * 1024,
        }
    }
}

#[derive(Debug)]
pub enum LogInitError {
    Io(std::io::Error),
    Appender(String),
    AlreadySet,
}

impl std::fmt::Display for LogInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LogInitError::Io(e) => write!(f, "ログフォルダを作れません: {e}"),
            LogInitError::Appender(e) => write!(f, "ログファイルを開けません: {e}"),
            LogInitError::AlreadySet => write!(f, "ログは初期化済みです"),
        }
    }
}
impl std::error::Error for LogInitError {}

/// ログを初期化する。戻り値の guard はアプリ終了まで保持すること（落とすと書き込みが止まる）。
pub fn init_logging(cfg: &LogConfig) -> Result<WorkerGuard, LogInitError> {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::{fmt, EnvFilter};

    std::fs::create_dir_all(&cfg.dir).map_err(LogInitError::Io)?;
    enforce_size_cap(&cfg.dir, &cfg.prefix, cfg.max_total_bytes).map_err(LogInitError::Io)?;
    let appender = tracing_appender::rolling::RollingFileAppender::builder()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(&cfg.prefix)
        .filename_suffix("jsonl")
        .max_log_files(cfg.max_files)
        .build(&cfg.dir)
        .map_err(|e| LogInitError::Appender(e.to_string()))?;
    let (nb, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&cfg.level));
    tracing_subscriber::registry()
        .with(filter)
        .with(
            fmt::layer()
                .json()
                .with_writer(nb)
                .with_current_span(false)
                .with_target(true),
        )
        .try_init()
        .map_err(|_| LogInitError::AlreadySet)?;
    Ok(guard)
}

/// 合計サイズが上限を超えていれば古いログから消す。
pub fn enforce_size_cap(dir: &Path, prefix: &str, max_total: u64) -> std::io::Result<()> {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with(prefix) || !name.ends_with(".jsonl") {
            continue;
        }
        let md = e.metadata()?;
        files.push((md.modified().unwrap_or(std::time::UNIX_EPOCH), md.len(), e.path()));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, len, p) in files {
        if total <= max_total {
            break;
        }
        std::fs::remove_file(&p)?;
        total = total.saturating_sub(len);
    }
    Ok(())
}

/// クラッシュ記録（ローカルにだけ保存する）。
#[derive(Debug, Clone, Serialize)]
pub struct CrashReport {
    pub time_unix_ms: u128,
    pub app: String,
    pub app_version: String,
    pub thread: String,
    pub message: String,
    pub location: Option<String>,
    pub backtrace: String,
    /// 書き出したファイル（書けなかったら None）
    #[serde(skip)]
    pub file: Option<PathBuf>,
}

pub type CrashCallback = Arc<dyn Fn(&CrashReport) + Send + Sync>;

/// panic 時にクラッシュ記録を書き、`on_crash` を呼ぶ（緊急保存・画面への通知用）。
pub fn install_panic_hook(crash_dir: PathBuf, app: &str, app_version: &str, on_crash: Option<CrashCallback>) {
    let app = app.to_string();
    let app_version = app_version.to_string();
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "（不明な panic）".to_string()
        };
        let mut report = CrashReport {
            time_unix_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            app: app.clone(),
            app_version: app_version.clone(),
            thread: std::thread::current().name().unwrap_or("（無名）").to_string(),
            message: sanitize(&message),
            location: info
                .location()
                .map(|l| format!("{}:{}:{}", sanitize(l.file()), l.line(), l.column())),
            backtrace: sanitize(&std::backtrace::Backtrace::force_capture().to_string()),
            file: None,
        };
        let _ = std::fs::create_dir_all(&crash_dir);
        let path = crash_dir.join(format!(
            "crash-{}-{}.json",
            report.time_unix_ms,
            std::process::id()
        ));
        if let Ok(json) = serde_json::to_string_pretty(&report) {
            if std::fs::write(&path, json).is_ok() {
                report.file = Some(path);
            }
        }
        tracing::error!(
            target: "panic",
            panic_message = %report.message,
            location = %report.location.as_deref().unwrap_or("-"),
            thread = %report.thread,
            "panic が発生しました"
        );
        if let Some(cb) = &on_crash {
            cb(&report);
        }
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_cap_removes_oldest() {
        let Ok(dir) = tempfile::tempdir() else { return };
        for (i, n) in ["a", "b", "c"].iter().enumerate() {
            let p = dir.path().join(format!("freight.2027-01-0{}.{n}.jsonl", i + 1));
            std::fs::write(&p, vec![b'x'; 1000]).ok();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::write(dir.path().join("other.txt"), vec![b'x'; 5000]).ok();
        enforce_size_cap(dir.path(), "freight", 2000).ok();
        let left: Vec<String> = std::fs::read_dir(dir.path())
            .map(|r| {
                r.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(left.len(), 3, "{left:?}");
        assert!(!left.iter().any(|n| n.contains(".a.jsonl")));
        assert!(left.iter().any(|n| n == "other.txt"));
    }

    #[test]
    fn replace_ignores_ascii_case() {
        let s = replace_ignore_ascii_case(
            r"c:\users\Taro\a.krf と C:\Users\TARO\b",
            r"C:\Users\taro",
            "%USERPROFILE%",
        );
        assert_eq!(s, r"%USERPROFILE%\a.krf と %USERPROFILE%\b");
        assert_eq!(
            replace_ignore_ascii_case("日本語 ABC abc", "abc", "x"),
            "日本語 x x"
        );
        assert_eq!(replace_ignore_ascii_case("abc", "", "x"), "abc");
    }

    #[test]
    fn sanitize_replaces_home() {
        if let Some(h) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let h = h.to_string_lossy().to_string();
            if h.len() > 3 {
                let s = sanitize(&format!("{h}/project.krf を開けません"));
                assert_eq!(s, "%USERPROFILE%/project.krf を開けません");
            }
        }
    }
}

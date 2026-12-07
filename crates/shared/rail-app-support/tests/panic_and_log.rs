//! T-010 受け入れ（ライブラリ部分）：意図的 panic でクラッシュ記録とログファイルが生成される。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rail_app_support::{init_logging, install_panic_hook, CrashReport, LogConfig};
use std::sync::{Arc, Mutex};

#[test]
fn panic_writes_crash_file_and_log_and_notifies() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let crashes = dir.path().join("crash");
    let guard = init_logging(&LogConfig::new(logs.clone(), "freight")).unwrap();
    tracing::info!(project = "試験", "起動しました");

    let seen: Arc<Mutex<Vec<CrashReport>>> = Arc::default();
    let s2 = seen.clone();
    install_panic_hook(
        crashes.clone(),
        "freight",
        "0.1.0",
        Some(Arc::new(move |r| s2.lock().unwrap().push(r.clone()))),
    );

    let h = std::thread::Builder::new()
        .name("calc-0".into())
        .spawn(|| panic!("意図的な panic です"))
        .unwrap();
    assert!(h.join().is_err());

    let got = seen.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].message, "意図的な panic です");
    assert_eq!(got[0].thread, "calc-0");
    let file = got[0].file.clone().expect("クラッシュ記録ファイル");
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(json["message"], "意図的な panic です");

    drop(guard); // 書き込みを確定
    let mut text = String::new();
    for e in std::fs::read_dir(&logs).unwrap() {
        text.push_str(&std::fs::read_to_string(e.unwrap().path()).unwrap());
    }
    let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(lines.iter().any(|l| l["fields"]["message"] == "起動しました"));
    assert!(lines
        .iter()
        .any(|l| l["fields"]["message"] == "panic が発生しました"
            && l["fields"]["panic_message"] == "意図的な panic です"
            && l["level"] == "ERROR"));
}

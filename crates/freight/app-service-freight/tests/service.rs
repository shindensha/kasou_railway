#![allow(clippy::unwrap_used, clippy::expect_used)]

use app_service_freight::calc::{diag_heavy_calc, CalcPool, JobOutcome, Progress};
use app_service_freight::Writer;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn writer_new_save_reopen_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("試験.krf");
    let w = Writer::spawn().unwrap();
    assert_eq!(w.current().unwrap(), None);
    let e = w.save().unwrap_err();
    assert_eq!(e.code, "E-GEN-002");
    let info = w.new_project(f.clone(), "九州貨物".into(), Some(7)).unwrap();
    assert_eq!(info.meta.name, "九州貨物");
    assert_eq!(info.meta.seed, 7);
    assert!(w.save().unwrap().meta.saved_at.is_some());
    assert_eq!(w.undo().unwrap_err().code, "E-EDT-001");
    w.close_project().unwrap();
    let again = w.open_project(f.clone()).unwrap();
    assert_eq!(again.meta.uuid, info.meta.uuid);
    // 既存ファイルへの新規作成は拒否（上書きしない）
    assert_eq!(w.new_project(f, "x".into(), None).unwrap_err().code, "E-DAT-008");
}

#[test]
fn failed_open_or_new_keeps_current_project() {
    let dir = tempfile::tempdir().unwrap();
    let ok_file = dir.path().join("ok.krf");
    let bad_file = dir.path().join("bad.krf");
    std::fs::write(&bad_file, "これはプロジェクトではありません".repeat(20)).unwrap();

    let w = Writer::spawn().unwrap();
    let info = w.new_project(ok_file.clone(), "既存".into(), Some(1)).unwrap();

    // 既存ファイルへの新規作成に失敗しても、開いているプロジェクトは維持される
    assert_eq!(
        w.new_project(ok_file.clone(), "上書き".into(), None)
            .unwrap_err()
            .code,
        "E-DAT-008"
    );
    assert_eq!(w.current().unwrap().unwrap().meta.uuid, info.meta.uuid);
    assert!(w.save().unwrap().meta.saved_at.is_some());

    // 壊れたファイル・存在しないファイルを開いて失敗しても、元のプロジェクトは維持される
    assert_eq!(w.open_project(bad_file).unwrap_err().code, "E-DAT-001");
    assert_eq!(
        w.open_project(dir.path().join("missing.krf")).unwrap_err().code,
        "E-DAT-008"
    );
    assert_eq!(w.current().unwrap().unwrap().meta.uuid, info.meta.uuid);
    assert!(w.save().unwrap().meta.saved_at.is_some());

    // 同じファイルを開き直すことはできる
    let reopened = w.open_project(ok_file).unwrap();
    assert_eq!(reopened.meta.uuid, info.meta.uuid);
}

#[test]
fn calc_runs_off_thread_reports_progress_and_cancels() {
    let pool = CalcPool::new();
    let events: Arc<Mutex<Vec<Progress>>> = Arc::default();
    let ev2 = events.clone();
    let sink = Arc::new(move |p: Progress| ev2.lock().unwrap().push(p));
    let job = pool
        .spawn("診断", sink.clone(), |ctx| diag_heavy_calc(ctx, 200, 1))
        .unwrap();
    // 呼び出し側はすぐ戻る（ブロックしない）
    assert!(pool.running().contains(&job) || !events.lock().unwrap().is_empty());
    for _ in 0..100 {
        if events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Progress::Finished { .. }))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let ev = events.lock().unwrap().clone();
    assert!(matches!(ev.first(), Some(Progress::Started { .. })));
    assert_eq!(
        ev.iter().filter(|e| matches!(e, Progress::Step { .. })).count(),
        20
    );
    assert!(matches!(ev.last(), Some(Progress::Finished { .. })));

    // 中断
    events.lock().unwrap().clear();
    let job2 = pool
        .spawn("長い計算", sink, |ctx| diag_heavy_calc(ctx, 60_000, 2))
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(pool.cancel(job2));
    for _ in 0..100 {
        if events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Progress::Cancelled { .. }))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|e| matches!(e, Progress::Cancelled { job } if *job == job2)));
    assert!(!pool.cancel(job2), "終わったジョブは中断できない");
    let _ = JobOutcome::Cancelled;
}

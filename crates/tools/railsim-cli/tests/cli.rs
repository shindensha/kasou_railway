//! T-008 受け入れ：`railsim-cli run fixtures/freight/mini.krf --json` が決定的な出力を返す。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_railsim-cli"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn run(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(bin()).args(args).output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into(),
        String::from_utf8_lossy(&o.stderr).into(),
    )
}

#[test]
fn fixture_run_is_deterministic_and_does_not_modify_input() {
    let fx = repo_root().join("fixtures/freight/mini.krf");
    let before = std::fs::read(&fx).unwrap();
    let a = run(&["run", fx.to_str().unwrap(), "--json"]);
    let b = run(&["run", fx.to_str().unwrap(), "--json"]);
    assert_eq!(a.0, 0, "{}", a.2);
    assert_eq!(a.1, b.1, "2回の出力が一致すること");
    let v: serde_json::Value = serde_json::from_str(&a.1).unwrap();
    assert_eq!(v["product"], "freight");
    assert_eq!(v["project"]["name"], "ミニ");
    assert_eq!(v["sim"]["steps"], 1000);
    assert_eq!(std::fs::read(&fx).unwrap(), before, "入力ファイルを変更しない");
    // 期待値（Linux で作成）と一致すること＝OS をまたいで決定論が保たれていること
    let expected: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(repo_root().join("fixtures/freight/mini.expected.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(v, expected);
}

#[test]
fn new_is_reproducible_and_bad_input_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let mk = |n: &str| {
        let p = dir.path().join(n);
        let r = run(&[
            "new",
            p.to_str().unwrap(),
            "--name",
            "再現",
            "--seed",
            "5",
            "--created-at",
            "1798761600000",
        ]);
        assert_eq!(r.0, 0, "{}", r.2);
        run(&["run", p.to_str().unwrap(), "--json"]).1
    };
    assert_eq!(mk("x.krf"), mk("y.krf"));
    let t = dir.path().join("t.krf");
    std::fs::write(
        &t,
        b"not sqlite at all, just text....................................................................",
    )
    .unwrap();
    let r = run(&["run", t.to_str().unwrap(), "--json"]);
    assert_eq!(r.0, 2);
    assert!(r.2.contains("E-DAT-001"), "{}", r.2);
    assert_eq!(run(&["run", dir.path().join("none.krf").to_str().unwrap()]).0, 2);
}

/// FT-202：品目・種類の検証ツール（循環・未定義の品目で終了コード 2）
#[test]
fn catalog_check_reports_cycles_and_undefined_products() {
    let (code, out, _) = run(&["catalog"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("品目 22 件"), "{out}");
    assert!(out.contains("誤り 0 件"), "{out}");
    let (code, out, _) = run(&["catalog", "--json"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["errors"], 0);
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("recipes.toml");
    std::fs::write(
        &bad,
        r#"
[[recipe]]
id = "a"
name = "石灰石→セメント"
kind = "processor"
outputs = { cement = 1.0 }
inputs = { limestone = 1.0 }
capacity_t_m2_day = 0.001
input_stock_days = 1
output_stock_days = 1

[[recipe]]
id = "b"
name = "セメント→石灰石"
kind = "processor"
outputs = { limestone = 1.0 }
inputs = { cement = 1.0, gold = 0.1 }
capacity_t_m2_day = 0.001
input_stock_days = 1
output_stock_days = 1
"#,
    )
    .unwrap();
    let (code, _, err) = run(&["catalog", "--recipes", bad.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert!(err.contains("循環"), "{err}");
    assert!(err.contains("gold"), "{err}");
}

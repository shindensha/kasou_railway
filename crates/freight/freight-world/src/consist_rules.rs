//! 連結順序の規則（F06 §4.3、FT-303・FT-305）。
//!
//! | 規則 | 内容 | 重さ |
//! |---|---|---|
//! | 危険物の隔離（機関車） | 引火性液体（国連分類 3）を積んだ車両は機関車の直前・直後に連結しない（間に1両以上） | エラー |
//! | 危険物の隔離（区分） | 区分の違う危険物の車両どうしを隣り合わせない | エラー |
//! | 特大貨物の控車 | 大物車（シキ）の前後には貨車（控車）をつなぐ。編成の端・機関車・大物車と隣り合わない | エラー |
//! | 重量配分 | 後ろ3分の1の貨車の総重量が、貨車全体の総重量の 50% を超えない | 警告 |
//!
//! 入力は先頭からの並び（[`Car`]）で、画面・保存には依存しない。
//!
//! trace: FT-303, FT-305

use crate::wagon::WagonCategory;
use serde::{Deserialize, Serialize};

/// 並びの中の1両。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Car {
    pub loco: bool,
    /// 貨車の区分（機関車・区分が未設定なら None）
    pub category: Option<WagonCategory>,
    /// 積んでいる危険物の区分（国連の分類番号。コンテナに入っていれば、その中で最も厳しいもの）
    pub hazmat: Option<String>,
    /// 総重量（自重＋積荷）[t]
    pub gross_t: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

/// 規則の違反。`positions` は先頭を 0 とする位置。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RuleIssue {
    pub severity: Severity,
    pub rule: &'static str,
    pub positions: Vec<usize>,
    pub message: String,
}

/// 規則の設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleParams {
    /// 機関車から離す危険物の区分
    pub keep_from_loco: Vec<String>,
    /// 後ろ3分の1の重量比の上限
    pub rear_ratio_max: f64,
}

impl Default for RuleParams {
    fn default() -> Self {
        Self {
            keep_from_loco: vec!["3".into()],
            rear_ratio_max: 0.5,
        }
    }
}

/// 並びを調べる。
pub fn check(cars: &[Car], p: &RuleParams) -> Vec<RuleIssue> {
    let mut out = Vec::new();
    for (i, c) in cars.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|j| cars.get(j));
        let next = cars.get(i + 1);
        if let Some(h) = &c.hazmat {
            if p.keep_from_loco.contains(h) && (prev.is_some_and(|x| x.loco) || next.is_some_and(|x| x.loco))
            {
                out.push(RuleIssue {
                    severity: Severity::Error,
                    rule: "hazmat_loco",
                    positions: vec![i],
                    message: format!(
                        "{} 両目の危険物（区分 {h}）が機関車と隣り合っています（間に1両以上はさむ）",
                        i + 1
                    ),
                });
            }
            if let Some(nx) = next {
                if let Some(h2) = &nx.hazmat {
                    if h2 != h {
                        out.push(RuleIssue {
                            severity: Severity::Error,
                            rule: "hazmat_mix",
                            positions: vec![i, i + 1],
                            message: format!(
                                "{}・{} 両目で区分の違う危険物（{h} と {h2}）が隣り合っています",
                                i + 1,
                                i + 2
                            ),
                        });
                    }
                }
            }
        }
        if c.category == Some(WagonCategory::Heavy) {
            let guard =
                |x: Option<&Car>| x.is_some_and(|y| !y.loco && y.category != Some(WagonCategory::Heavy));
            if !guard(prev) || !guard(next) {
                out.push(RuleIssue {
                    severity: Severity::Error,
                    rule: "heavy_guard",
                    positions: vec![i],
                    message: format!("{} 両目の大物車の前後に控車（貨車）が必要です", i + 1),
                });
            }
        }
    }
    let wagons: Vec<(usize, f64)> = cars
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.loco)
        .map(|(i, c)| {
            (
                i,
                if c.gross_t.is_finite() {
                    c.gross_t.max(0.0)
                } else {
                    0.0
                },
            )
        })
        .collect();
    if wagons.len() >= 3 && p.rear_ratio_max.is_finite() {
        let total: f64 = wagons.iter().map(|w| w.1).sum();
        let k = wagons.len().div_ceil(3);
        let rear = &wagons[wagons.len() - k..];
        let rear_t: f64 = rear.iter().map(|w| w.1).sum();
        if total > 0.0 && rear_t / total > p.rear_ratio_max + 1e-9 {
            out.push(RuleIssue {
                severity: Severity::Warning,
                rule: "rear_heavy",
                positions: rear.iter().map(|w| w.0).collect(),
                message: format!(
                    "重い貨車が後ろに寄っています（後ろ {k} 両で全体の {:.0}%、上限 {:.0}%）",
                    rear_t / total * 100.0,
                    p.rear_ratio_max * 100.0
                ),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loco() -> Car {
        Car {
            loco: true,
            category: None,
            hazmat: None,
            gross_t: 100.0,
        }
    }
    fn wagon(cat: WagonCategory, hazmat: Option<&str>, gross_t: f64) -> Car {
        Car {
            loco: false,
            category: Some(cat),
            hazmat: hazmat.map(Into::into),
            gross_t,
        }
    }

    #[test]
    fn hazmat_isolation() {
        let p = RuleParams::default();
        let tank = |h| wagon(WagonCategory::Tank, Some(h), 60.0);
        let empty = wagon(WagonCategory::Covered, None, 20.0);
        // 機関車の直後の引火性液体はエラー、1両はさめばよい
        let bad = check(&[loco(), tank("3"), empty.clone()], &p);
        assert_eq!(bad.len(), 1);
        assert_eq!((bad[0].rule, bad[0].positions.clone()), ("hazmat_loco", vec![1]));
        assert!(check(&[loco(), empty.clone(), tank("3")], &p).is_empty());
        // 後ろの機関車（推進・後補機）の直前もだめ
        assert_eq!(
            check(&[loco(), empty.clone(), tank("3"), loco()], &p)[0].positions,
            vec![2]
        );
        // 区分 8 は機関車の隣でもよいが、区分 3 と隣り合うとエラー
        assert!(check(&[loco(), tank("8"), empty.clone()], &p).is_empty());
        let mix = check(&[loco(), empty.clone(), tank("3"), tank("8")], &p);
        assert_eq!(
            (mix[0].rule, mix[0].positions.clone()),
            ("hazmat_mix", vec![2, 3])
        );
        // 同じ区分どうしは隣り合ってよい
        assert!(check(&[loco(), empty, tank("3"), tank("3")], &p).is_empty());
    }

    #[test]
    fn heavy_needs_guard_wagons() {
        let p = RuleParams::default();
        let shiki = wagon(WagonCategory::Heavy, None, 150.0);
        let guard = wagon(WagonCategory::Flat, None, 20.0);
        let ok = check(&[loco(), guard.clone(), shiki.clone(), guard.clone()], &p);
        assert!(ok.iter().all(|x| x.rule != "heavy_guard"), "{ok:?}");
        // 機関車の直後・編成の最後はエラー
        let e = check(&[loco(), shiki.clone(), guard.clone()], &p);
        assert!(e
            .iter()
            .any(|x| x.rule == "heavy_guard" && x.positions == vec![1]));
        let e = check(&[loco(), guard.clone(), shiki.clone()], &p);
        assert!(e
            .iter()
            .any(|x| x.rule == "heavy_guard" && x.positions == vec![2]));
        // 大物車どうしは控車にならない
        let e = check(&[loco(), guard.clone(), shiki.clone(), shiki, guard], &p);
        assert_eq!(e.iter().filter(|x| x.rule == "heavy_guard").count(), 2);
    }

    #[test]
    fn rear_heavy_warning() {
        let p = RuleParams::default();
        let light = wagon(WagonCategory::Covered, None, 15.0);
        let heavy = wagon(WagonCategory::Hopper, None, 50.0);
        // 6両のうち後ろ2両に 100 t（全体 160 t の 62.5%）
        let cars = [
            loco(),
            light.clone(),
            light.clone(),
            light.clone(),
            light.clone(),
            heavy.clone(),
            heavy.clone(),
        ];
        let w = check(&cars, &p);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].severity, Severity::Warning);
        assert_eq!(w[0].positions, vec![5, 6]);
        assert!(w[0].message.contains("62%"));
        // 重い貨車を前に寄せれば警告なし
        let cars = [
            loco(),
            heavy.clone(),
            heavy,
            light.clone(),
            light.clone(),
            light.clone(),
            light,
        ];
        assert!(check(&cars, &p).is_empty());
        // 非有限・負の重量や非有限の比率上限でも安全に処理される
        let weird = [
            loco(),
            wagon(WagonCategory::Covered, None, f64::NAN),
            wagon(WagonCategory::Covered, None, -10.0),
            wagon(WagonCategory::Covered, None, 20.0),
        ];
        assert_eq!(check(&weird, &p).len(), 1);
        let nan_p = RuleParams {
            rear_ratio_max: f64::NAN,
            ..p
        };
        assert!(check(&weird, &nan_p).is_empty());
    }
}

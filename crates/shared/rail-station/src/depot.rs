//! 車両基地・留置線（04章 §10、STN-012・STN-015、T-213）。
//!
//! - 収容能力：`floor((有効長 + 連結間隔) / (編成長 + 連結間隔))`（1本の留置線に縦列で留置する）
//! - 留置計画の検査：編成の長さの合計（＋連結間隔）が有効長を超えない（収容超過）こと、
//!   出庫の順に出せること（片側が車止めの線路は手前の端からしか出せない＝先入れ後出し、
//!   両側が開いた線路はどちらの端からでも出せる）
//!
//! trace: T-213

use serde::{Deserialize, Serialize};

/// 縦列に留置する編成どうしの間隔 [m]
pub const COUPLING_GAP_M: f64 = 2.0;

/// 留置線の出入り口。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// 片側が車止め（奥）で、手前の端からだけ出入りする
    OneEnd,
    /// 両端から出入りできる
    BothEnds,
}

/// 長さ `train_len_m` の編成を何本留置できるか。
pub fn capacity(effective_len_m: f64, train_len_m: f64) -> u32 {
    if !(effective_len_m.is_finite() && train_len_m.is_finite())
        || train_len_m <= 0.0
        || effective_len_m <= 0.0
    {
        return 0;
    }
    ((effective_len_m + COUPLING_GAP_M) / (train_len_m + COUPLING_GAP_M))
        .floor()
        .max(0.0) as u32
}

/// 留置する編成。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stabled {
    pub name: String,
    pub length_m: f64,
    /// 出庫の順（小さいほど先に出る）
    pub depart_order: u32,
}

/// 留置計画の誤り（STN-015）。
#[derive(Debug, Clone, PartialEq, Serialize, thiserror::Error)]
pub enum StablingIssue {
    #[error(
        "収容超過：編成の長さの合計 {need_m:.1} m（間隔を含む）が有効長 {effective_m:.1} m を超えています"
    )]
    Over { need_m: f64, effective_m: f64 },
    #[error("順序の矛盾：「{blocked}」は「{blocking}」より先に出庫しますが、「{blocking}」が手前にあって出られません")]
    Order { blocked: String, blocking: String },
}

/// 1本の留置線の計画を調べる。`consists` は奥（車止め側、両端が開いていれば a 端側）から手前の順。
pub fn check_track(effective_len_m: f64, access: Access, consists: &[Stabled]) -> Vec<StablingIssue> {
    let mut out = Vec::new();
    if consists.is_empty() {
        return out;
    }
    let need =
        consists.iter().map(|c| c.length_m).sum::<f64>() + COUPLING_GAP_M * (consists.len() - 1) as f64;
    if need > effective_len_m + 1e-9 {
        out.push(StablingIssue::Over {
            need_m: need,
            effective_m: effective_len_m,
        });
    }
    // 出庫の順に、出せる端から取り出せるか（同じ出庫順なら手前側から先に出す）
    let mut rest: Vec<&Stabled> = consists.iter().collect();
    let mut order: Vec<(usize, &Stabled)> = consists.iter().enumerate().collect();
    order.sort_by_key(|(idx, c)| (c.depart_order, std::cmp::Reverse(*idx)));
    for (_, c) in order {
        let last = rest.len() - 1;
        let at_outer = std::ptr::eq(rest[last], c);
        let at_inner = access == Access::BothEnds && std::ptr::eq(rest[0], c);
        if at_outer {
            rest.pop();
        } else if at_inner {
            rest.remove(0);
        } else {
            // 手前にあって先に出られない編成
            let blocking = rest[last].name.clone();
            out.push(StablingIssue::Order {
                blocked: c.name.clone(),
                blocking,
            });
            // 以降の判定を続けるため、取り除いて進める
            if let Some(i) = rest.iter().position(|x| std::ptr::eq(*x, c)) {
                rest.remove(i);
            }
        }
        if rest.is_empty() {
            break;
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn st(name: &str, length_m: f64, depart_order: u32) -> Stabled {
        Stabled {
            name: name.into(),
            length_m,
            depart_order,
        }
    }

    #[test]
    fn capacity_formula() {
        // (400 + 2) / (200 + 2) = 1.99… → 1 本、(406 + 2) / 202 = 2.02 → 2 本
        assert_eq!(capacity(400.0, 200.0), 1);
        assert_eq!(capacity(406.0, 200.0), 2);
        assert_eq!(capacity(100.0, 200.0), 0);
        assert_eq!(capacity(400.0, 0.0), 0);
    }

    #[test]
    fn over_capacity_is_detected() {
        // T-213 の受け入れ条件：収容超過の留置計画が検出される
        let v = check_track(400.0, Access::OneEnd, &[st("A", 200.0, 1), st("B", 200.0, 0)]);
        assert_eq!(
            v,
            vec![StablingIssue::Over {
                need_m: 402.0,
                effective_m: 400.0
            }]
        );
        assert!(v[0].to_string().starts_with("収容超過"));
        assert!(check_track(402.0, Access::OneEnd, &[st("A", 200.0, 1), st("B", 200.0, 0)]).is_empty());
    }

    #[test]
    fn departure_order_on_dead_end_track() {
        // 奥の A が先に出ようとすると、手前の B がふさぐ
        let v = check_track(1000.0, Access::OneEnd, &[st("A", 100.0, 0), st("B", 100.0, 1)]);
        assert_eq!(
            v,
            vec![StablingIssue::Order {
                blocked: "A".into(),
                blocking: "B".into()
            }]
        );
        // 両端から出られる線路なら奥（a 端側）からも出られる
        assert!(check_track(1000.0, Access::BothEnds, &[st("A", 100.0, 0), st("B", 100.0, 1)]).is_empty());
        // 同じ出庫順なら手前側から出せるので矛盾しない
        assert!(check_track(1000.0, Access::OneEnd, &[st("A", 100.0, 1), st("B", 100.0, 1)]).is_empty());
        // 3本の真ん中が最初に出るのは両端開きでも矛盾
        let v = check_track(
            1000.0,
            Access::BothEnds,
            &[st("A", 100.0, 1), st("B", 100.0, 0), st("C", 100.0, 2)],
        );
        assert_eq!(v.len(), 1);
    }
}

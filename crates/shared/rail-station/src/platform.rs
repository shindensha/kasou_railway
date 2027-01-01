//! 有効長（04章 §2.4、STN-003、T-202）。
//!
//! 有効長は、線路の両端から他線路との支障限界（警標）までを除いた長さ。分岐器の端では
//! 線間が 3.6 m になる所（番数 N なら分岐器から約 3.6·N m）まで、車止めの端では 0 m を除く。
//! 停車できるのは `編成長 + 停止余裕（既定 5 m） ≤ 有効長` のとき。
//!
//! trace: T-202

use serde::Serialize;

/// 停止余裕 [m]（04章 §2.4）
pub const STOP_MARGIN_M: f64 = 5.0;
/// 支障限界での線間 [m]
pub const FOULING_SPACING_M: f64 = 3.6;

/// 線路の端の種類（有効長の既定値に使う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndKind {
    /// 分岐器（番数）
    Switch(u8),
    /// 車止め・線路の終端
    Buffer,
    /// 普通の継ぎ目・駅の外へ続く
    Open,
}

pub fn fouling_m(e: EndKind) -> f64 {
    match e {
        EndKind::Switch(n) => FOULING_SPACING_M * f64::from(n),
        EndKind::Buffer | EndKind::Open => 0.0,
    }
}

/// 有効長の既定値 [m]（0 未満にはしない）。
pub fn default_effective_len(seg_len_m: f64, a: EndKind, b: EndKind) -> f64 {
    (seg_len_m - fouling_m(a) - fouling_m(b)).max(0.0)
}

/// 有効長が足りない。
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
#[error("編成長 {train_m:.1} m＋停止余裕 {margin_m:.0} m が有効長 {effective_m:.1} m を超えています")]
pub struct StopError {
    pub train_m: f64,
    pub margin_m: f64,
    pub effective_m: f64,
}

/// 有効長 `effective_m` の番線に、長さ `train_m` の編成が停車・留置できるか（AC-04-6）。
pub fn check_stop(train_m: f64, effective_m: f64) -> Result<(), StopError> {
    if train_m + STOP_MARGIN_M <= effective_m + 1e-9 {
        Ok(())
    } else {
        Err(StopError {
            train_m,
            margin_m: STOP_MARGIN_M,
            effective_m,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn effective_length_and_stop_check() {
        // 両端が 10 番の分岐器の 400 m の線路：36 m ずつ除く
        assert!(
            (default_effective_len(400.0, EndKind::Switch(10), EndKind::Switch(10)) - 328.0).abs() < 1e-9
        );
        assert_eq!(
            default_effective_len(300.0, EndKind::Switch(12), EndKind::Buffer),
            300.0 - 43.2
        );
        assert_eq!(
            default_effective_len(50.0, EndKind::Switch(16), EndKind::Switch(16)),
            0.0
        );
        // 編成長 222 m は有効長 227 m ちょうどなら停車できる、226 m なら誤り
        assert!(check_stop(222.0, 227.0).is_ok());
        let e = check_stop(222.0, 226.0).unwrap_err();
        assert_eq!(
            e.to_string(),
            "編成長 222.0 m＋停止余裕 5 m が有効長 226.0 m を超えています"
        );
    }
}

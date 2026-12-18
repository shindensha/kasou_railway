//! 資源モデルと占有時間（ブロッキングタイム）の計算（DES-06 §3、T-501）。
//!
//! ```text
//! s = t_head(信号確認点) − t_setup − t_sight
//! e = t_head(区間終端 + 過走余裕 + 列車長) + t_release      … t_tail(x) = t_head(x + L)
//! ```
//!
//! 位置は列車の経路に沿った距離 [m]（経路の起点を 0）。走行の結果は「先頭の位置と時刻」の
//! 折れ線（[`Motion`]）で受け取る。停車は同じ位置で時刻が進む点として表す。
//!
//! trace: T-501

use crate::time::{TimeMs, SECOND};
use serde::{Deserialize, Serialize};

/// 列車を占有する資源（DES-06 §3.1）。番号は線路網の側の ID。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Resource {
    /// 閉塞区間
    Block(i64),
    /// 進路要素（分岐器を含む軌道回路・交差部）
    RouteElement(i64),
    /// 番線の停車区間
    Platform(i64),
    /// 単線駅間の方向（同じ向きなら共有、逆向きは排他）
    SingleTrackDir(i64),
    /// 通票（票券閉塞）
    Token(i64),
}

impl Resource {
    pub fn label_ja(&self) -> &'static str {
        match self {
            Resource::Block(_) => "閉塞区間",
            Resource::RouteElement(_) => "進路",
            Resource::Platform(_) => "番線",
            Resource::SingleTrackDir(_) => "単線区間",
            Resource::Token(_) => "通票",
        }
    }
}

/// 占有時間の既定値（DES-06 §3.2・§3.4）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BlockingParams {
    /// 進路設定時間：分岐器なし
    pub setup_plain_ms: TimeMs,
    /// 進路設定時間：分岐器あり（転換時間 + 4s）
    pub setup_switch_ms: TimeMs,
    /// 確認・反応時間
    pub sight_ms: TimeMs,
    /// 解錠時間
    pub release_ms: TimeMs,
    /// 単線区間の方向転換時間
    pub reversal_ms: TimeMs,
}

impl Default for BlockingParams {
    fn default() -> Self {
        Self {
            setup_plain_ms: 2 * SECOND,
            setup_switch_ms: 10 * SECOND,
            sight_ms: 9 * SECOND,
            release_ms: 3 * SECOND,
            reversal_ms: 5 * SECOND,
        }
    }
}

impl BlockingParams {
    /// 準備時間を一切足さない（例題の検算・図表の「走行だけ」の帯）。
    pub const ZERO: BlockingParams = BlockingParams {
        setup_plain_ms: 0,
        setup_switch_ms: 0,
        sight_ms: 0,
        release_ms: 0,
        reversal_ms: 0,
    };
}

/// 先頭の位置と時刻の折れ線。`s_m` は単調非減少、`t_ms` は単調増加（同じ位置での停車を含む）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    pub points: Vec<(f64, TimeMs)>,
}

impl Motion {
    /// 一定速度で `from_m` から `to_m` まで、`t0` に `from_m` を通る。
    pub fn constant(from_m: f64, to_m: f64, t0: TimeMs, v_mps: f64) -> Self {
        let v = if v_mps.is_finite() { v_mps.max(1e-6) } else { 1e-6 };
        let dt = ((to_m - from_m) / v * 1000.0).round() as TimeMs;
        Self {
            points: vec![(from_m, t0), (to_m, t0 + dt)],
        }
    }

    /// 先頭が位置 `x` に初めて達する時刻。経路の手前は最初の時刻（発車前・始発）、
    /// 先は最後の時刻（終着で止まったまま）。
    pub fn t_head(&self, x: f64) -> Option<TimeMs> {
        let first = *self.points.first()?;
        if x <= first.0 {
            return Some(first.1);
        }
        for w in self.points.windows(2) {
            let ((s0, t0), (s1, t1)) = (w[0], w[1]);
            if x <= s1 && s1 > s0 {
                let f = (x - s0) / (s1 - s0);
                return Some(t0 + ((t1 - t0) as f64 * f).round() as TimeMs);
            }
        }
        self.points.last().map(|p| p.1)
    }

    /// 経路の終わりの位置
    pub fn end_m(&self) -> f64 {
        self.points.last().map_or(0.0, |p| p.0)
    }
}

/// 進路設定の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setup {
    /// 分岐器なし（自動閉塞の閉塞信号など）
    Plain,
    /// 分岐器あり（場内・出発の進路）
    Switch,
    /// 信号で守られていない（番線の停車など）：設定・確認の時間を足さない
    None,
}

/// 列車が1つの資源を使う範囲。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceUse {
    pub res: Resource,
    /// 資源の始端・終端（経路上の位置）[m]
    pub enter_m: f64,
    pub exit_m: f64,
    /// 信号確認点 [m]（ふつう `enter_m` より手前）
    pub sight_m: f64,
    /// 過走余裕 [m]
    pub overlap_m: f64,
    pub setup: Setup,
    /// 単線区間で列車が進む向き（下り=true）。そのほかは向きを問わない
    pub down: Option<bool>,
}

/// 占有時間の帯。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Occupation {
    pub res: Resource,
    pub train: i64,
    pub s: TimeMs,
    pub e: TimeMs,
    pub down: Option<bool>,
}

/// 列車 `train`（編成長 `length_m`）の、資源ごとの占有時間（DES-06 §3.2）。
pub fn blocking_times(
    train: i64,
    motion: &Motion,
    length_m: f64,
    uses: &[ResourceUse],
    p: &BlockingParams,
) -> Vec<Occupation> {
    let mut out = Vec::with_capacity(uses.len());
    for u in uses {
        let (Some(head), Some(clear)) = (
            motion.t_head(u.sight_m.min(u.enter_m)),
            motion.t_head(u.exit_m + u.overlap_m.max(0.0) + length_m.max(0.0)),
        ) else {
            continue;
        };
        let pre = match u.setup {
            Setup::Plain => p.setup_plain_ms + p.sight_ms,
            Setup::Switch => p.setup_switch_ms + p.sight_ms,
            Setup::None => 0,
        };
        let post = p.release_ms
            + if matches!(u.res, Resource::SingleTrackDir(_)) {
                p.reversal_ms
            } else {
                0
            };
        let s = head - pre;
        out.push(Occupation {
            res: u.res,
            train,
            s,
            e: clear.max(s) + post,
            down: u.down,
        });
    }
    out
}

/// 等間隔でない閉塞の境界（経路上の位置、昇順）から、閉塞区間の使用範囲を作る（自動閉塞の本線）。
///
/// 信号確認点は、`aspects` 現示なら区間の入口から `aspects − 2` 区間手前の信号の、さらに
/// `sight_distance_m` 手前（DES-06 §3.2）。`ids[i]` は区間 `[bounds[i], bounds[i+1]]` の資源 ID。
pub fn line_uses(
    bounds: &[f64],
    ids: &[i64],
    aspects: usize,
    sight_distance_m: f64,
    overlap_m: f64,
) -> Vec<ResourceUse> {
    let back = aspects.saturating_sub(2);
    bounds
        .windows(2)
        .zip(ids)
        .enumerate()
        .map(|(i, (w, id))| {
            let signal = bounds[i.saturating_sub(back)];
            ResourceUse {
                res: Resource::Block(*id),
                enter_m: w[0],
                exit_m: w[1],
                sight_m: signal - sight_distance_m,
                overlap_m,
                setup: Setup::Plain,
                down: None,
            }
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// DES-06 §3.2 の数値例：120km/h、閉塞区間 800m、列車長 200m、確認点は入口の 900m 手前、
    /// 過走余裕 50m → 72.5 秒
    #[test]
    fn textbook_example_72_5s() {
        let v: f64 = 120.0 / 3.6;
        let m = Motion {
            points: vec![(0.0, 0), (3000.0, (3000.0 / v * 1000.0).round() as TimeMs)],
        };
        let u = ResourceUse {
            res: Resource::Block(1),
            enter_m: 900.0,
            exit_m: 1700.0,
            sight_m: 0.0,
            overlap_m: 50.0,
            setup: Setup::Plain,
            down: None,
        };
        let o = blocking_times(7, &m, 200.0, std::slice::from_ref(&u), &BlockingParams::default());
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].e - o[0].s, 72_500);
        assert_eq!(o[0].s, -11_000);
        // 分岐器ありの進路では設定時間が 8s 増える
        let sw = ResourceUse {
            setup: Setup::Switch,
            ..u
        };
        let o = blocking_times(7, &m, 200.0, &[sw], &BlockingParams::default());
        assert_eq!(o[0].e - o[0].s, 80_500);
    }

    #[test]
    fn stop_extends_occupation() {
        // 1000m 地点で 60 秒停車する列車：停車中は後端が抜けないので占有が延びる
        let pass = Motion {
            points: vec![(0.0, 0), (2000.0, 100_000)],
        };
        let stop = Motion {
            points: vec![(0.0, 0), (1000.0, 50_000), (1000.0, 110_000), (2000.0, 160_000)],
        };
        let u = ResourceUse {
            res: Resource::Platform(3),
            enter_m: 800.0,
            exit_m: 1000.0,
            sight_m: 800.0,
            overlap_m: 0.0,
            setup: Setup::None,
            down: None,
        };
        let a = blocking_times(
            1,
            &pass,
            100.0,
            std::slice::from_ref(&u),
            &BlockingParams::default(),
        );
        let b = blocking_times(1, &stop, 100.0, &[u], &BlockingParams::default());
        assert_eq!(a[0].s, 40_000);
        assert_eq!(a[0].e, 55_000 + 3000);
        assert_eq!(b[0].s, 40_000);
        assert_eq!(b[0].e, 115_000 + 3000);
    }

    #[test]
    fn line_uses_sight_points() {
        let b = [0.0, 1000.0, 2000.0, 3000.0];
        let u3 = line_uses(&b, &[1, 2, 3], 3, 200.0, 50.0);
        assert_eq!(u3.len(), 3);
        assert_eq!(u3[2].sight_m, 1000.0 - 200.0);
        let u2 = line_uses(&b, &[1, 2, 3], 2, 200.0, 50.0);
        assert_eq!(u2[2].sight_m, 2000.0 - 200.0);
        // 始発の手前は発車時刻で始まる（経路の手前は最初の時刻）
        let m = Motion::constant(0.0, 3000.0, 10_000, 25.0);
        let o = blocking_times(1, &m, 100.0, &u3[..1], &BlockingParams::ZERO);
        assert_eq!(o[0].s, 10_000);
        assert_eq!(m.t_head(1150.0), Some(10_000 + 46_000));
        assert_eq!(m.t_head(9999.0), Some(130_000));
        assert_eq!(m.end_m(), 3000.0);
    }
}
